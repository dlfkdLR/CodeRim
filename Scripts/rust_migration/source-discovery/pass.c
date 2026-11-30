#include "coderim_source_discovery.h"
#include <assert.h>
#include <stdio.h>

// Compare every dispatch and retained continuation with the released rotation and byte policy.
static void check_pass(size_t count, size_t start, int64_t maximum, size_t expires, unsigned workload) {
    const int64_t minimum = 8;
    CRSourceRefreshPass pass = {.cursor = start};
    int64_t parsed = 0, fingerprint = 0;
    size_t preferred = 0;
    int more = 0;
    for (size_t i = 0; i < count; i++) {
        size_t current = (start + i) % count;
        int64_t remaining = maximum - parsed - fingerprint;
        CRSourceRefreshStep step = cr_source_refresh_next(&pass, count, maximum, minimum, i < expires);
        if (remaining <= 0 || (i != 0 && i >= expires)) {
            assert(step.byte_limit == 0 && pass.visited == i);
            more = 1;
            break;
        }
        int64_t reserved = i + 1 < count && remaining >= minimum * 2 ? minimum : 0;
        assert(step.index == current && step.byte_limit == remaining - reserved);
        assert(pass.visited == i + 1 && pass.cursor == (current + 1) % count);
        if ((workload + i) % 5 == 0) continue; // A read/step error yields no bytes.
        int64_t read = (workload + current) % 5, verified = (i + workload / 3) % 4;
        int pending = (current + workload) % 3 == 0;
        if (pending) {
            more = 1;
            if (!preferred && remaining < maximum) preferred = current + 1;
        }
        cr_source_refresh_complete(&pass, current, read, verified, pending);
        parsed += read;
        fingerprint += verified;
        assert(pass.processed == parsed && pass.fingerprint == fingerprint);
    }
    assert(pass.preferred_plus_one == preferred && pass.has_more == more);
}

int main(void) {
    unsigned checks = 0;
    const int64_t budgets[] = {1, 7, 8, 15, 16, 17, 31, 32, 33, INT64_MAX};
    for (size_t count = 0; count <= 12; count++) {
        for (size_t start = 0; start < (count ? count : 1); start++) {
            for (size_t expiry = 0; expiry <= count + 1; expiry++) {
                for (size_t k = 0; k < sizeof(budgets) / sizeof(budgets[0]); k++) {
                    for (unsigned workload = 0; workload < 7; workload++) {
                        check_pass(count, start, budgets[k], expiry, workload);
                        checks++;
                    }
                }
            }
        }
    }
    printf("Matched %u rotated source passes\n", checks);
    return 0;
}

