#pragma once

#include <stdbool.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct BlueCallBackend BlueCallBackend;

// Creates the in-process Tokio service runtime. Returns nullptr on failure.
BlueCallBackend *bluecall_backend_new(void);
// 0 = started, 1 = another instance was activated, 2 = startup failure.
int bluecall_backend_last_start_status(void);
// Queues a tagged camelCase UiCommand JSON object without blocking the caller.
bool bluecall_backend_send(BlueCallBackend *backend, const char *command_json);
// Returns a fresh malloc-like CString snapshot. Release it with free_string.
char *bluecall_backend_snapshot(BlueCallBackend *backend);
void bluecall_backend_free_string(char *value);
// Shuts down the Rust runtime and service actors. Call exactly once.
void bluecall_backend_free(BlueCallBackend *backend);

#ifdef __cplusplus
}
#endif
