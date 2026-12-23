#pragma once
#include <cstddef>
#include <cstdint>
#include <thread>
#include "client.h"

// Small prototype C++ API over the C ABI for Arduino-ESP32.
//
// Call begin() in setup() to open Wi-Fi/session and start the Rust runtime
// task, then use subscribe(), publish() and update() from the normal Arduino
// setup()/loop() flow. update() drains the bounded receive queue and invokes
// the subscription callback on the Arduino loop task.
class Moqumoqu {
public:
    using MessageCallback = void (*)(const uint8_t *data, size_t length);

    Moqumoqu() = default;
    Moqumoqu(const Moqumoqu &) = delete;
    Moqumoqu &operator=(const Moqumoqu &) = delete;

    bool begin();
    bool begin(const MoqConfig &config);
    // Erase the stored Wi-Fi/relay/certificate configuration from NVS so the
    // next begin() enters USB provisioning mode. Call before begin().
    static bool erase_config();
    bool subscribe(const char *ns, const char *track, MessageCallback callback = nullptr);
    bool publish_track(const char *ns, const char *track);
    bool publish(const char *text);
    bool publish(const uint8_t *data, size_t length);
    int update();
    bool reconnect();
    void stop();
    void close();

private:
    bool start_runtime();
    MoqClient *client_ = nullptr;
    MessageCallback callback_ = nullptr;
    std::thread runtime_;
    uint8_t message_[2048]{};
};
