#ifndef SONIQ_ENGINE_H
#define SONIQ_ENGINE_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Control-thread API only: not callable from an audio callback.
 * A handle is opaque; its lifetime ends at soniq_destroy().
 * Incoming JSON is borrowed for this call. soniq_command returns NULL on
 * queue admission or an owned UTF-8 error message. soniq_snapshot returns
 * owned UTF-8 JSON. Release every non-NULL result with soniq_free_string(),
 * never free(). Asynchronous failures appear in the snapshot. */
uint64_t soniq_create(void);
void soniq_destroy(uint64_t handle);
char *soniq_command(uint64_t handle, const char *command_json);
char *soniq_snapshot(uint64_t handle);
void soniq_free_string(char *returned_string);

#ifdef __cplusplus
}
#endif
#endif
