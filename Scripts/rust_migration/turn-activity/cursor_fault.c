// A concurrent rewrite can change the checkpoint bytes after the event was decoded.
// Drive that interleaving and a short read through the real incremental cursor.
#include "coderim_transcript.h"

#include <assert.h>
#include <fcntl.h>
#include <string.h>
#include <unistd.h>

static const char started[] = "{\"type\":\"task_started\"}";
static const char aborted[] = "{\"type\":\"turn_aborted\"}";

enum mutation { NONE, REWRITE, TRUNCATE };

struct fixture {
    int fd;
    enum mutation next;
};

static bool decode(void *context, const uint8_t *bytes, size_t count, CRTurnEvent *out) {
    struct fixture *fixture = context;
    if (count != sizeof(started) - 1) return false;
    if (memcmp(bytes, started, count) == 0) {
        out->kind = 1;
    } else if (memcmp(bytes, aborted, count) == 0) {
        out->kind = 2;
    } else {
        return false;
    }
    out->since = 204.5;
    if (fixture->next == REWRITE) {
        assert(pwrite(fixture->fd, aborted, count, 0) == (ssize_t)count);
    } else if (fixture->next == TRUNCATE) {
        assert(ftruncate(fixture->fd, 0) == 0);
    }
    fixture->next = NONE;
    return true;
}

static bool read_cursor(CRTurnCursor *cursor, struct fixture *fixture, size_t length,
                        double modified, CRTurnEvent *out) {
    CRTurnMetadata metadata = {.device = 1, .inode = 10, .size = length, .modified = modified};
    return cr_turn_cursor_read(cursor, fixture->fd, metadata, 4 * 1024 * 1024, fixture, decode, out);
}

int main(int argc, char **argv) {
    assert(argc == 2);
    _Static_assert(sizeof(started) == sizeof(aborted), "Fixture rewrite preserves size.");
    struct fixture fixture = {.fd = open(argv[1], O_RDWR | O_CREAT | O_EXCL, 0600),
                              .next = REWRITE};
    assert(fixture.fd >= 0);
    const size_t length = sizeof(started) - 1;
    assert(write(fixture.fd, started, length) == (ssize_t)length);
    assert(write(fixture.fd, "\n", 1) == 1);
    CRTurnCursor cursor = {0};
    CRTurnEvent event = {0};
    assert(read_cursor(&cursor, &fixture, length + 1, 1, &event) && event.kind == 1);
    assert(pwrite(fixture.fd, "x\n", 2, length + 1) == 2);
    assert(read_cursor(&cursor, &fixture, length + 3, 2, &event) && event.kind == 2);

    // Preserve the object representation, including padding, to check failed reads.
    unsigned char saved[sizeof(cursor)];
    memcpy(saved, &cursor, sizeof(cursor));
    event = (CRTurnEvent){.since = -7, .kind = 42};
    assert(pwrite(fixture.fd, started, length, 0) == (ssize_t)length);
    fixture.next = TRUNCATE;
    assert(!read_cursor(&cursor, &fixture, length + 3, 3, &event));
    assert(memcmp(saved, &cursor, sizeof(cursor)) == 0);
    assert(event.since == -7 && event.kind == 42);
    assert(pwrite(fixture.fd, started, length, 0) == (ssize_t)length);
    assert(pwrite(fixture.fd, "\n", 1, length) == 1);
    assert(read_cursor(&cursor, &fixture, length + 1, 4, &event) && event.kind == 1);
    assert(close(fixture.fd) == 0);
    return 0;
}
