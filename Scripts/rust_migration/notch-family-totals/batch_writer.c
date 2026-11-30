#include <assert.h>
#include <sqlite3.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static unsigned batch_count;

// Change the synthetic WAL after the first 128-root SELECT finishes and
// before the second one acquires its read snapshot.
static int trace(unsigned event, void *context, void *statement, void *detail) {
    (void)event;
    (void)detail;
    const char *sql = sqlite3_sql(statement);
    const char *file = sqlite3_db_filename(context, "main");
    const char *fixture = getenv("CODERIM_FAMILY_FIXTURE");
    if (!file || !fixture || strcmp(file, fixture) || !sql || !strstr(sql, "WITH RECURSIVE family(")) return 0;
    if (++batch_count != 2) return 0;

    sqlite3 *writer = NULL;
    assert(sqlite3_open_v2(fixture, &writer, SQLITE_OPEN_READWRITE, NULL) == SQLITE_OK);
    assert(sqlite3_exec(writer, "UPDATE usage_events SET input_tokens=84", NULL, NULL, NULL) == SQLITE_OK);
    assert(sqlite3_close(writer) == SQLITE_OK);
    return 0;
}

static int observe_open(const char *name, sqlite3 **db, int flags, const char *vfs) {
    int status = sqlite3_open_v2(name, db, flags, vfs);
    if (status == SQLITE_OK && *db) sqlite3_trace_v2(*db, SQLITE_TRACE_STMT, trace, *db);
    return status;
}

__attribute__((used, section("__DATA,__interpose"))) static const struct {
    const void *replacement;
    const void *original;
} hook = { (const void *)observe_open, (const void *)sqlite3_open_v2 };
