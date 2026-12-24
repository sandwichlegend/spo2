---
name: spo2
description: Measures CPU, memory, energy and heat on this computer with the spo2 command. Use before starting heavy parallel work, when checking whether a change made a command faster or lighter, when a build, test or server is unexpectedly slow or growing, or when asked what the computer was doing earlier.
---

# spo2

`spo2` needs no root and no running app. Run `spo2 help` for every flag.

| Question | Command |
| --- | --- |
| Is there room for more parallel work? | `spo2 now` |
| What does this command cost? | `spo2 run -- cargo build` |
| Is this running server busy or leaking? | `spo2 now --pid PID --for 30s` |
| Did my change help? | two reports, then `spo2 compare` |
| Why was it slow a while ago? | `spo2 history --since 30m` |

Don't wrap every command. Use `run` when the cost matters.

## Before parallel work

Read the `free` line of `spo2 now`. Start no more jobs than it has free cores and memory for. If memory pressure is `high` or `critical`, start none.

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
- If a note says other work was running, say so or measure again.

## Reading the numbers

- `run` keeps the command's output and exit code. Its report is on stderr, each line starting with `spo2:`. For JSON use `--report FILE`. The other commands take `--json`.
- CPU is in cores. Peak memory is sampled, so a brief spike can be missed.
- `energy` is the command's own CPU energy, on a Mac. `mac`, or `machine` on Linux, is the whole computer, including other work. Don't credit that line to the command.
- `run` waits for the command to end. For a server use `now --pid`, or `run --timeout 30s`.
- `history` works only if the user has switched it on, in the SpO2 app or with `spo2 history on` on Linux. If it's off, tell them and don't change it yourself.
