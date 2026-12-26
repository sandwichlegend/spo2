---
name: spo2
description: Measures CPU, memory, energy and heat on this computer and added SSH servers with the spo2 command. Use before starting heavy parallel work, when checking whether a change made a command faster or lighter, when a build, test or server is unexpectedly slow or growing, or when asked what any computer in the fleet was doing earlier.
---

# spo2

`spo2` needs no root and no running app. Run `spo2 help` for every flag.

| Question | Command |
| --- | --- |
| Which servers are configured? | `spo2 servers --json` |
| Is this computer ready for parallel work? | `spo2 now` |
| Is a specific server busy? | `spo2 now --on NAME` |
| Which server in the fleet has room? | `spo2 now --all` |
| What does a command cost here or on a server? | `spo2 run [--on NAME] [--dir DIR] -- cargo build` |
| Is a running process busy or leaking? | `spo2 now [--on NAME] --pid PID --for 30s` |
| Did my change help? | two reports, then `spo2 compare` |
| Why was a computer slow earlier? | `spo2 history [--on NAME] --since 30m` |

Don't wrap every command. Use `run` when the cost matters.

## Before parallel work

Read the `free` line of `spo2 now` (or `spo2 now --all` across your fleet). Start no more jobs than the server has free cores and memory for. If memory pressure is `high` or `critical`, start none.

## Working with servers over SSH

- Run `spo2 servers --json` to list added servers before passing `--on NAME`.
- Use `spo2 now --all --json` to inspect this computer and every added server in parallel. A failed server is reported while the rest still answer.
- `spo2 history --on NAME` reads history directly from that server and saves nothing on the client.
- `spo2 run --on NAME [--dir DIR] -- COMMAND` starts in the server's home directory unless `--dir` is given and copies no files. `--report FILE` writes the JSON report on this client with the server's name. Ctrl-C or a lost connection stops the command and its children.
- Commands never ask questions. Only `spo2 servers add NAME` prompts, and only in a terminal. If an agent gets an untrusted host key error or a missing `spo2` error, report it and ask the user to run `spo2 servers add NAME` in a terminal. Never edit SSH trust or install remote binaries without user confirmation.

## Comparing a change

```sh
spo2 run --warmup 1 --runs 5 --report before.json -- make test
# make the change
spo2 run --warmup 1 --runs 5 --report after.json -- make test
spo2 compare before.json after.json
```

- Repeat only commands that are safe to run many times.
- A build with nothing to do is fast. To time a full build, have the command clean first: `-- sh -c 'cargo clean && cargo build'`.
- Claim a difference only when the verdict is `less` or `more`. `no clear difference` and `too few runs` are not results.
- If a note says other work was running or the two reports ran on different servers, say so or measure again.

## Reading the numbers

- `run` keeps the command's output and exit code. Its report is on stderr, each line starting with `spo2:`. For JSON use `--report FILE`. The other commands take `--json`.
- CPU is in cores. Peak memory is sampled, so a brief spike can be missed.
- `energy` is the command's own CPU energy, on a Mac. `mac`, or `machine` on Linux, is the whole computer, including other work. Don't credit that line to the command.
- `run` waits for the command to end. For a server process use `now --pid`, or `run --timeout 30s`.
- `history` works only if the user has switched it on, in the SpO2 app on Mac or with `spo2 history on` on Linux. If it's off, tell them and don't change it yourself.
