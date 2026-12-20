/* Read process resource accounting for the isolated benchmark's child. */
#include <CoreGraphics/CoreGraphics.h>
#include <errno.h>
#include <inttypes.h>
#include <libproc.h>
#include <mach/mach_time.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/sysctl.h>

static int visible_notches(int pid) {
    CFArrayRef windows = CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly, kCGNullWindowID);
    if (!windows) return -1;
    int count = 0;
    for (CFIndex i = 0; i < CFArrayGetCount(windows); i++) {
        CFDictionaryRef window = CFArrayGetValueAtIndex(windows, i);
        CFNumberRef owner = CFDictionaryGetValue(window, kCGWindowOwnerPID);
        CFNumberRef layer = CFDictionaryGetValue(window, kCGWindowLayer);
        int owner_value, layer_value;
        if (owner && layer && CFNumberGetValue(owner, kCFNumberIntType, &owner_value) &&
            CFNumberGetValue(layer, kCFNumberIntType, &layer_value) && owner_value == pid && layer_value == 25)
            count++;
    }
    CFRelease(windows);
    return count;
}

static int session_locked(void) {
    CFDictionaryRef session = CGSessionCopyCurrentDictionary();
    if (!session) return -1;
    CFTypeRef flag = CFDictionaryGetValue(session, CFSTR("CGSSessionScreenIsLocked"));
    int locked = flag && CFEqual(flag, kCFBooleanTrue);
    CFRelease(session);
    return locked;
}

static double milliseconds(uint64_t ticks, mach_timebase_info_data_t timebase) {
    return (double)ticks * timebase.numer / timebase.denom / 1e6;
}

static int process_timebase(mach_timebase_info_data_t *timebase) {
    if (mach_timebase_info(timebase) != KERN_SUCCESS) return 0;
#if defined(__x86_64__)
    // Rosetta translates the observer's clock, but proc_pid_rusage returns
    // native kernel ticks for the target. Resolve the host frequency once.
    int translated = 0;
    size_t size = sizeof translated;
    if (sysctlbyname("sysctl.proc_translated", &translated, &size, NULL, 0) != 0)
        return errno == ENOENT;
    if (size != sizeof translated) return 0;
    if (translated) {
        uint64_t hz = 0;
        size = sizeof hz;
        if (sysctlbyname("hw.tbfrequency", &hz, &size, NULL, 0) != 0 ||
            size != sizeof hz || !hz || hz > UINT32_MAX) return 0;
        timebase->numer = 1000000000;
        timebase->denom = (uint32_t)hz;
    }
#endif
    return 1;
}

static int sample(int pid, mach_timebase_info_data_t timebase) {
    // XNU fills the V6 lifetime peak before fill_task_rusage reads the current
    // footprint. A growing process can gain a page between those reads. Always
    // measure current first, then the peak for that same process. Keep the later
    // V6 footprint as a separate observation, even when it exceeds that peak.
    struct rusage_info_v0 first = {0};
    struct rusage_info_v6 usage = {0};
    if (proc_pid_rusage(pid, RUSAGE_INFO_V0, (rusage_info_t *)&first) != 0 ||
        proc_pid_rusage(pid, RUSAGE_INFO_V6, (rusage_info_t *)&usage) != 0 ||
        !first.ri_proc_start_abstime || first.ri_proc_start_abstime != usage.ri_proc_start_abstime ||
        first.ri_proc_exit_abstime || usage.ri_proc_exit_abstime)
        return 1;
    double cpu_ms = milliseconds(usage.ri_user_time + usage.ri_system_time, timebase);
    // Runnable time accumulates across threads and can exceed elapsed time.
    printf("{\"session_locked\":%d,\"visible_notches\":%d,\"cpu_ms\":%.8f,\"resident_bytes\":%" PRIu64
           ",\"footprint_bytes\":%" PRIu64 ",\"peak_footprint_bytes\":%" PRIu64 ",\"v6_footprint_bytes\":%" PRIu64
           ",\"interrupt_wakeups\":%" PRIu64 ",\"package_idle_wakeups\":%" PRIu64
           ",\"disk_read_bytes\":%" PRIu64 ",\"disk_written_bytes\":%" PRIu64
           ",\"logical_writes\":%" PRIu64 ",\"energy_nj\":%" PRIu64
           ",\"user_cpu_ms\":%.8f,\"system_cpu_ms\":%.8f,\"runnable_ms\":%.8f,\"pageins\":%" PRIu64 "}\n",
           session_locked(), visible_notches(pid), cpu_ms, usage.ri_resident_size,
           first.ri_phys_footprint, usage.ri_lifetime_max_phys_footprint, usage.ri_phys_footprint,
           usage.ri_interrupt_wkups, usage.ri_pkg_idle_wkups, usage.ri_diskio_bytesread,
           usage.ri_diskio_byteswritten, usage.ri_logical_writes, usage.ri_energy_nj,
           milliseconds(usage.ri_user_time, timebase), milliseconds(usage.ri_system_time, timebase),
           milliseconds(usage.ri_runnable_time, timebase), usage.ri_pageins);
    return 0;
}

int main(int argc, char **argv) {
    int stream = argc == 3 && strcmp(argv[1], "--stream") == 0;
    if (argc != 2 && !stream) return 1;
    char *end;
    long pid = strtol(argv[argc - 1], &end, 10);
    if (*end || pid <= 0 || pid > INT32_MAX) return 1;
    mach_timebase_info_data_t timebase;
    if (!process_timebase(&timebase)) return 1;
    if (!stream) return sample((int)pid, timebase);

    for (int request; (request = getchar()) != EOF;) {
        if (request != '\n' || sample((int)pid, timebase) || fflush(stdout)) return 1;
    }
    return ferror(stdin) ? 1 : 0;
}
