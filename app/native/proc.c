#include "proc.h"

#include <errno.h>
#include <libproc.h>
#include <mach/mach_time.h>
#include <signal.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/wait.h>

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

static void forward(int number, siginfo_t *info, void *context) {
    (void)context;
    received = number;
    // A Ctrl-C at the terminal reaches the command by itself. Twice makes many tools quit hard.
    if (info->si_pid != 0 && child > 0) kill(child, number);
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

void spo2_await_exit(int32_t pid) {
    siginfo_t info;
    while (waitid(P_PID, (id_t)pid, &info, WEXITED | WNOWAIT) != 0 && errno == EINTR) {}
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
