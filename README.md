# SpO2

An open-source system monitor for the Mac menu bar and desktop. It shows CPU per core, GPU, memory, clocks, temperatures, power, fans, network, disk, battery and the busiest processes.

You build your own menu bar item. Choose components, drag them into order and pick a look for each one. There are four themes. macOS is a Mac app of today, light or dark. Bondi is translucent, in the colors of the first iMacs. Aqua is Mac OS X 10.4 Tiger. Classic is Mac OS 8.

| macOS | Classic |
| --- | --- |
| ![SpO2 in the macOS theme](docs/macos.png) | ![SpO2 in the Classic theme](docs/classic.png) |

| Aqua | Bondi |
| --- | --- |
| ![SpO2 in the Aqua theme](docs/aqua.png) | ![SpO2 in the Bondi theme](docs/bondi.png) |

| Popover | Each app's connections |
| --- | --- |
| ![The menu bar popover](docs/popover.png) | ![The Network page with an app's servers open](docs/network.png) |

The app drew these from sample data, except Bondi, which is a photograph of it in a virtual machine. A virtual machine has no GPU or sensor readings.

The app needs an Apple Silicon Mac. It is tested on one machine, an M6 desktop with macOS 27.3. The [command line](#on-linux) also runs on Linux.

## Install

Download the signed app with the [GitHub CLI](https://cli.github.com) and unzip it into `/Applications`:

```sh
gh release download --repo sandwichlegend/spo2 --pattern SpO2.zip
ditto -x -k SpO2.zip /Applications
open /Applications/SpO2.app
```

Or build from source below.

## Build

You need Xcode's command line tools and [Rust](https://rustup.rs).

```sh
cargo run --manifest-path bundle/Cargo.toml -- mac --install
open /Applications/SpO2.app
```

Run the first line again to update. Without `--install`, the app stays in `dist/`.

`bundle/` builds the app and the `spo2` program, draws the icon, puts `spo2` at `Contents/Helpers/spo2` inside the bundle, and signs both. The default build is signed for your own Mac only. To build a signed and notarized app for other Macs, use [Release](#release).

## Use

- Click the menu bar item for the popover. Right-click it for the menu.
- Open the window from either one, or by opening the app again.
- Point at a graph to take every reading back to that moment, including the process list.
- Press **Measure** before a build or an export, and stop when it ends. The **Recorder** tab adds up its time, CPU, heat and energy, and compares two runs.
- The Recorder also logs high CPU, heat and short memory that last ten seconds or more. It graphs the last 24 hours too, or another length you choose in **General**.
- Switch on **Notify me of trouble** in **General** to get a notification when one of those starts.
- The **Network** page lists each interface with its addresses, and it and the **Disk** page rank processes by their traffic.
- **Apps** on the **Network** page shows what each app sent and received, and the servers it spoke to, also while SpO2 was closed if history is on. Servers are addresses, not names. One an app spoke to for less than two seconds may show as Other traffic. Macs only.
- SpO2 asks on first launch whether to save history. The switch is in **General**. With history on, the server keeps recording after the app quits and starts at login. Turning history off deletes the files.
- Set a menu bar component to stay hidden until its reading matters.
- Change the menu bar in the window's **Menu bar** tab. The previews are drawn by the same code as the real thing.

Settings are kept in `~/Library/Application Support/SpO2/config.json`. SpO2 reads that file at launch.

Saved history sits next to it, readable only by you. Nothing is sent anywhere.

- `history.jsonl` has one line per minute for as long as you keep history: averages for each reading, the CPU's peak and the busiest process. Percentages are 0 to 100, temperatures are Celsius, and traffic is bytes per second. `at` is seconds since 1970.
- `events.json` has the latest 30 runs and incidents.
- `connections.jsonl` has the servers each app connected to, by the hour: addresses, ports, times and bytes.

To keep a length of history that **General** doesn't offer, set `history_hours` in `config.json` to anything from 1 to 720 and reopen SpO2.

## Command line and coding agents

The `spo2` program inside the bundle is both the server and the command line. It needs neither root nor the app running. Install it from the built app:

```sh
/Applications/SpO2.app/Contents/Helpers/spo2 install   # links ~/.local/bin/spo2
spo2 skill install                                     # teaches coding agents when to use it
```

| Command | Answers |
| --- | --- |
| `spo2 now` | Is the Mac busy, with what, and how much is free? Add `--pid` to watch one process and its children. |
| `spo2 run -- cargo build` | What did this command cost in time, CPU, memory and energy? |
| `spo2 compare a.json b.json` | Did a change help? It takes two reports from `spo2 run --runs 5 --report FILE`, and gives no verdict on fewer than 3 runs each. |
| `spo2 history --since 30m` | What happened earlier? It needs saved history switched on. |

`spo2 run` passes the command's output and exit code through, and reports on stderr. CPU time is exact for every process the command waited for. Memory and energy are sampled, so very short processes can be missed, and the report says when they were. `spo2 skill` prints the [skill](skill/spo2/SKILL.md), and `spo2 skill install --project` puts it in the current project instead of your home folder.

### On Linux

The same commands run on x86-64 Linux, without the app. Download the binary and install it:

```sh
gh release download --repo sandwichlegend/spo2 --pattern spo2-linux-x86_64 --output spo2
chmod +x spo2
./spo2 install                 # links ~/.local/bin/spo2
spo2 history on --keep 7d      # keeps history, 24 hours unless you say otherwise
```

It is one static file that needs nothing else. To build it from source on a Mac instead, install the target, build the binary, and copy `dist/spo2-linux-x86_64` to the Linux computer as `spo2`:

```sh
rustup target add x86_64-unknown-linux-musl
cargo run --manifest-path bundle/Cargo.toml -- linux   # makes dist/spo2-linux-x86_64
```

`history on` starts the server as a systemd service under your own account. It keeps recording after you log out and starts with the computer. `spo2 history off` stops it and deletes the saved history. Everything is kept in `~/.local/share/spo2`.

Temperature and fans show where the hardware reports them, and GPU use on AMD only. Power is the processor's, not the whole computer's. Outside AMD chips with built-in graphics only root may read it, so `history on` prints a one-time `sudo` step. A command's own energy isn't available on Linux. [docs/server.md](docs/server.md#what-linux-reads-differently) has the details.

## What the numbers mean

- **Clocks are requested clocks.** macOS reports the speed a core was asked to run at while awake. With every core busy, an M6 really runs about 7% slower than that. An idle core can show a high clock.
- **GPU use is the time the GPU is switched on.** Activity Monitor uses a different counter and often shows a higher figure.
- **Temperatures are averages** of the sensors on the CPU or GPU cores.
- **CPU power is hidden** on chips that don't report it, such as the M6. The whole-machine figure is still there.
- **Process figures** cover processes your user may inspect. CPU is a percentage of one core, so it can pass 100%.

## How it works

| Part | Job |
| --- | --- |
| `engine/` | The `spo2` program. Samples the Mac through Apple's frameworks, keeps history and the recorder, serves the app and runs every command. On Linux it reads `/proc`, `/sys` and system calls |
| `app/` | Client of the server. Draws the menu bar, popover and window, and writes `config.json` |
| `bundle/` | Builds the app and the Linux program |

Everything is Rust, and the interface uses [Rune](https://github.com/anomalyco/rune). The app connects to `spo2 serve` over a Unix socket in `~/Library/Application Support/SpO2/server.sock`, starting the server when nobody answers. With history on, the server keeps recording after the app quits and starts at login. [docs/server.md](docs/server.md) describes the protocol.

Temperatures, clocks, power and GPU use come from interfaces Apple doesn't document. They need no password or extra permission. A macOS update can break them, and the App Store wouldn't accept them.

## Develop

```sh
cd engine && cargo test && cargo clippy --all-targets && cargo build --release
cd app && cargo test && cargo clippy --all-targets
cd app && SPO2_HELPER=../engine/target/release/spo2 cargo run
cd app && cargo run --features snapshots -- --snap out.png --scene classic
```

`SPO2_HELPER` points a development build of the app at a local `spo2` binary.

The last command draws a scene to a file without opening a window. Add `--panel` for the popover, or use `--list-scenes` to see the choices.

### Release

You build and publish releases from a Mac. One-time setup is a `Developer ID Application` certificate in your keychain and a notarytool profile named `spo2`:

```sh
xcrun notarytool store-credentials spo2
```

To cut a release, bump `version` in `app/Cargo.toml`, `engine/Cargo.toml`, and `bundle/Cargo.toml`, update their `Cargo.lock` files, and merge to `main`. From a clean, up-to-date `main` checkout, run:

```sh
cargo run --manifest-path bundle/Cargo.toml -- release
```

The command builds the Linux binary and the Mac app, signs and notarizes the app, and publishes both to GitHub as `v<version>`. Set `SIGN_IDENTITY` if your keychain holds more than one `Developer ID Application` certificate.

### The Blood version

The [`blood` branch](https://github.com/sandwichlegend/spo2/tree/blood) has the server and commands written in [Blood](https://github.com/anomalyco/blood), a young language. Both versions speak the same protocol and share the saved files, so the app works with either server. Only one server runs at a time.

To check that the two still agree, build `spo2` on that branch and name it here:

```sh
cd engine && SPO2_OTHER=/path/to/blood/spo2 cargo test --test parity -- --ignored
```

## License

MIT

The Classic theme uses ChicagoFLF, which its author put in the public domain.
