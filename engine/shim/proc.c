#include "proc.h"

#include <errno.h>
#include <libproc.h>
#include <mach/mach_time.h>
#include <signal.h>
#include <string.h>
#include <sys/event.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static uint64_t nanoseconds(uint64_t ticks) {
    static mach_timebase_info_data_t base;
    if (base.denom == 0) mach_timebase_info(&base);
    return (uint64_t)((__uint128_t)ticks * base.numer / base.denom);
}

bool spo2_process(int32_t pid, Spo2Process *out) {
    struct rusage_info_v6 use;
    struct proc_bsdshortinfo info;
    if (pid <= 0 || proc_pid_rusage(pid, RUSAGE_INFO_V6, (rusage_info_t *)&use) != 0) return false;
    memset(out, 0, sizeof *out);
    // An exited child still has its totals, though no longer a parent or a name.
    if (proc_pidinfo(pid, PROC_PIDT_SHORTBSDINFO, 0, &info, sizeof info) == sizeof info) out->parent = (int32_t)info.pbsi_ppid;
    out->pid = pid;
    out->start = use.ri_proc_start_abstime;
    out->cpu_ns = nanoseconds(use.ri_user_time + use.ri_system_time);
    out->memory = use.ri_phys_footprint;
    out->energy_nj = use.ri_energy_nj;
    proc_name(pid, out->name, sizeof out->name);
    return true;
}

size_t spo2_processes(Spo2Process *out, size_t room) {
    static int32_t pids[8192];
    int count = proc_listallpids(pids, sizeof pids);
    size_t found = 0;
    for (int i = 0; i < count && found < room; i++) found += spo2_process(pids[i], &out[found]);
    return found;
}

static volatile sig_atomic_t child, received;

// Whether a terminal sent this signal, for a Ctrl-C. It then went to the command as well, as both are
// in the terminal's foreground group. macOS names the terminal app as the sender. Unlike whoever
// types `kill`, that has no terminal of its own.
static bool from_terminal(pid_t sender) {
    pid_t group = getpgrp();
    if (getpgid(child) != group || (tcgetpgrp(0) != group && tcgetpgrp(1) != group && tcgetpgrp(2) != group)) return false;
    struct proc_bsdinfo info;
    return proc_pidinfo(sender, PROC_PIDTBSDINFO, 0, &info, sizeof info) == sizeof info && (info.pbi_flags & PROC_FLAG_CTTY) == 0;
}

static void forward(int number, siginfo_t *info, void *context) {
    (void)context;
    received = number;
    if (child <= 0) return;
    // Twice makes many tools quit hard.
    if ((number == SIGINT || number == SIGQUIT) && (info->si_pid == 0 || from_terminal(info->si_pid))) return;
    kill(child, number);
}

void spo2_forward_signals(int32_t pid) {
    child = pid;
    received = 0;
    struct sigaction action = {.sa_flags = SA_SIGINFO | SA_RESTART};
    action.sa_sigaction = forward;
    sigaction(SIGINT, &action, NULL);
    sigaction(SIGTERM, &action, NULL);
    sigaction(SIGHUP, &action, NULL);
    sigaction(SIGQUIT, &action, NULL);
}

int32_t spo2_signalled(void) { return received; }

// Blocks until the child `pid` exits, and leaves it unreaped so it can still be measured.
static void await_exit(int32_t pid) {
    siginfo_t info;
    while (waitid(P_PID, (id_t)pid, &info, WEXITED | WNOWAIT) != 0 && errno == EINTR) {}
}

static bool exited_now(int32_t pid) {
    siginfo_t info;
    memset(&info, 0, sizeof info);
    return waitid(P_PID, (id_t)pid, &info, WEXITED | WNOWAIT | WNOHANG) == 0 && info.si_pid == pid;
}

int32_t spo2_watch_exit(int32_t pid) {
    int kq = kqueue();
    if (kq < 0) return -1;
    struct kevent ev;
    EV_SET(&ev, (uintptr_t)pid, EVFILT_PROC, EV_ADD | EV_ONESHOT, NOTE_EXIT, 0, NULL);
    if (kevent(kq, &ev, 1, NULL, 0, NULL) < 0) {
        close(kq);
        return -1;
    }
    return kq;
}

bool spo2_poll_exit(int32_t kq, int32_t pid, uint64_t timeout_ns) {
    if (exited_now(pid)) return true;
    if (kq < 0) {
        await_exit(pid);
        return true;
    }
    uint64_t deadline = clock_gettime_nsec_np(CLOCK_MONOTONIC) + timeout_ns;
    while (true) {
        uint64_t now = clock_gettime_nsec_np(CLOCK_MONOTONIC);
        uint64_t rem = deadline > now ? deadline - now : 0;
        struct timespec ts = {(time_t)(rem / 1000000000), (long)(rem % 1000000000)};
        struct kevent ev;
        int n = kevent(kq, NULL, 0, &ev, 1, &ts);
        if (n > 0) {
            await_exit(pid);
            return true;
        }
        if (exited_now(pid)) return true;
        if (n == 0 || errno != EINTR) return false;
    }
}

void spo2_unwatch_exit(int32_t kq) {
    if (kq >= 0) close(kq);
}

int32_t spo2_reap(int32_t pid, uint64_t *cpu_ns, uint64_t *largest) {
    struct rusage use = {0};
    int status = 0;
    while (wait4(pid, &status, 0, &use) < 0 && errno == EINTR) {}
    child = 0;
    *cpu_ns = (uint64_t)(use.ru_utime.tv_sec + use.ru_stime.tv_sec) * 1000000000 +
              (uint64_t)(use.ru_utime.tv_usec + use.ru_stime.tv_usec) * 1000;
    *largest = (uint64_t)use.ru_maxrss;
    return WIFSIGNALED(status) ? 128 + WTERMSIG(status) : WEXITSTATUS(status);
}
