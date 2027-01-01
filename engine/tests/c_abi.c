/* A consumer can compile with the published header, never referencing Rust layout. */
#include "soniq_engine.h"
#include <assert.h>
#include <stddef.h>
#include <string.h>

int main(void) {
    uint64_t engine = soniq_create();
    assert(engine != 0);

    char *snapshot = soniq_snapshot(engine);
    assert(snapshot && strstr(snapshot, "\"contract_version\":1") != NULL);
    assert(strstr(snapshot, "\"state\":\"Idle\"") != NULL);
    soniq_free_string(snapshot);

    /* A null result acknowledges queue admission, not completion of playback. */
    assert(soniq_command(engine, "{\"type\":\"SetVolume\",\"mode\":\"Software\",\"value_linear\":1.0}") == NULL);
    char *error = soniq_command(engine, "{not json}");
    assert(error != NULL && *error != '\0');
    soniq_free_string(error);

    soniq_destroy(engine);
    soniq_destroy(engine);  /* A stale handle is never dereferenced. */
    snapshot = soniq_snapshot(engine);
    assert(snapshot && strstr(snapshot, "\"state\":\"Error\"") != NULL);
    soniq_free_string(snapshot);
    soniq_free_string(NULL);
    return 0;
}
