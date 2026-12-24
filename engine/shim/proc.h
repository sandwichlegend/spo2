// One process at a time, and the plumbing for running a command and measuring what it starts.
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef struct {
    int32_t pid, parent;
    uint64_t start;  // Tells a reused pid from the original.
    uint64_t cpu_ns;
    uint64_t memory;     // Physical footprint, as in Activity Monitor.
    uint64_t energy_nj;  // Spent by its CPU time. No GPU or anything else.
    char name[32];
} Spo2Process;

// Fills `out` with one process. False when it's gone or belongs to another user.
bool spo2_process(int32_t pid, Spo2Process *out);
// Fills `out` with every process macOS lets this user inspect, and returns how many.
size_t spo2_processes(Spo2Process *out, size_t room);
// Passes on to `pid` the interrupts, hangups and terminations another process sends to this one.
void spo2_forward_signals(int32_t pid);
// The signal last received, or 0.
int32_t spo2_signalled(void);
// Watches `pid` for exit without reaping it. Returns a kqueue fd, or -1 if already gone.
int32_t spo2_watch_exit(int32_t pid);
// Waits up to `timeout_ns` for `pid` to exit, leaving it unreaped. True once it has exited.
bool spo2_poll_exit(int32_t kq, int32_t pid, uint64_t timeout_ns);
// Closes the handle returned by `spo2_watch_exit`.
void spo2_unwatch_exit(int32_t kq);
// Reaps `pid`. CPU time and the largest process count everything it started and waited for.
// Returns its exit code, or 128 and the signal that ended it.
int32_t spo2_reap(int32_t pid, uint64_t *cpu_ns, uint64_t *largest);
