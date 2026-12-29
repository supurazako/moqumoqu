#pragma once
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif
typedef struct MoqClient MoqClient;
enum { MOQ_OK = 0, MOQ_IDLE = 0, MOQ_MESSAGE = 1, MOQ_ERROR = -1, MOQ_TOO_SMALL = -2, MOQ_OVERFLOW = -3 };
typedef struct {
    const char *ssid;
    const char *password;
    const char *relay;
    const uint8_t *cert_der;
    size_t cert_len;
} MoqConfig;
// Open Wi-Fi and one pinned MOQT session on the main task. Call `moq_run` on
// the main task after starting the C++ application loop in another thread.
// Close the handle with `moq_close` after `moq_run` returns.
MoqClient *moq_open(void);
// Open with an in-memory configuration instead of NVS provisioning.
// Intended for development sketches; keep production credentials in NVS.
MoqClient *moq_open_config(const MoqConfig *config);
// Run Tokio continuously on the main task until `moq_stop` is called.
int moq_run(MoqClient *client);
// Stop `moq_run` from the application loop.
void moq_stop(MoqClient *client);
// Add one subscription to the session. Names are borrowed NUL-terminated
// strings for this call only. Returns MOQ_OK or MOQ_ERROR.
int moq_subscribe(MoqClient *client, const char *ns, const char *track);
// Add one publisher track to the session. Returns MOQ_OK or MOQ_ERROR.
int moq_publish_track(MoqClient *client, const char *ns, const char *track);
// Recreate the session and its saved subscription/publisher tracks after a
// disconnect. Returns MOQ_OK or MOQ_ERROR; retry later on failure.
int moq_reconnect(MoqClient *client);
// Publish one object on the publisher track. Empty objects are allowed when
// data is NULL and len is 0. Returns MOQ_OK or MOQ_ERROR.
int moq_publish(MoqClient *client, const uint8_t *data, size_t len);
// Poll without blocking. Received objects come from a bounded queue; a short
// buffer drops the message and reports the required size. MOQ_OVERFLOW means
// one or more queued objects were dropped and should be reported by the app.
// The output is bytes, without a trailing NUL.
int moq_poll(MoqClient *client, uint8_t *out, size_t capacity, size_t *length);
// Close a live handle on the main task after `moq_run` returns and the
// application loop has finished.
void moq_close(MoqClient *client);
#ifdef __cplusplus
}
#endif
