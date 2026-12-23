#include <Arduino.h>
#include <cstring>
#include "esp_err.h"
#include "esp_pthread.h"
#include "nvs.h"
#include "nvs_flash.h"
#include "Moqumoqu.h"

// Connect needs roughly 44 KB of stack for the TLS/QUIC handshake on Basic.
// Run open() on a temporary thread with that stack, then free it and run the
// steady-state Tokio loop on a smaller runtime thread. The Arduino loop task
// stays at its normal 8 KB stack for M5Unified callbacks.
static constexpr size_t OPEN_STACK_SIZE = 49152;
static constexpr size_t RUNTIME_STACK_SIZE = 32768;

extern "C" {
int moq_arduino_console_read(uint8_t *buf, size_t len) {
    size_t count = 0;
    while (count < len && Serial.available() > 0) {
        int value = Serial.read();
        if (value < 0) {
            break;
        }
        buf[count++] = static_cast<uint8_t>(value);
    }
    return static_cast<int>(count);
}

int moq_arduino_console_write(const uint8_t *buf, size_t len) {
    size_t written = Serial.write(buf, len);
    Serial.flush();
    return static_cast<int>(written);
}
}

static bool moq_platform_init() {
#if defined(CONFIG_IDF_TARGET_ESP32P4)
    // Arduino-ESP32 owns USB Serial/JTAG as a write-only secondary console,
    // so use Arduino Serial for Tab5 provisioning input and output. The
    // certificate line is larger than the default 256-byte RX buffer.
    Serial.setRxBufferSize(16384);
    Serial.setTxBufferSize(2048);
    Serial.begin(115200);
    // Arduino-ESP32 initializes ESP-Hosted lazily from its WiFi library.
    // The Rust archive calls esp_wifi APIs directly, so bring up the SDIO
    // link to the C6 companion through the Arduino core first.
    return hostedInitWiFi();
#else
    return true;
#endif
}

bool Moqumoqu::erase_config() {
    esp_err_t err = nvs_flash_init();
    if (err != ESP_OK && err != ESP_ERR_NVS_NO_FREE_PAGES) {
        return false;
    }
    nvs_handle_t handle = 0;
    if (nvs_open("moqumoqu", NVS_READWRITE, &handle) != ESP_OK) {
        return false;
    }
    err = nvs_erase_all(handle);
    if (err == ESP_OK) {
        err = nvs_commit(handle);
    }
    nvs_close(handle);
    return err == ESP_OK;
}

bool Moqumoqu::begin() {
    if (client_) {
        return true;
    }
    if (!moq_platform_init()) {
        return false;
    }
    MoqClient *opened = nullptr;
    esp_pthread_cfg_t cfg = esp_pthread_get_default_config();
    cfg.stack_size = OPEN_STACK_SIZE;
    cfg.thread_name = "moq_open";
    esp_pthread_set_cfg(&cfg);
    std::thread opener([&opened]() { opened = moq_open(); });
    opener.join();
    if (!opened) {
        return false;
    }
    client_ = opened;
    return start_runtime();
}

bool Moqumoqu::begin(const MoqConfig &config) {
    if (client_) {
        return true;
    }
    if (!moq_platform_init()) {
        return false;
    }
    MoqClient *opened = nullptr;
    esp_pthread_cfg_t cfg = esp_pthread_get_default_config();
    cfg.stack_size = OPEN_STACK_SIZE;
    cfg.thread_name = "moq_open";
    esp_pthread_set_cfg(&cfg);
    std::thread opener([&opened, &config]() { opened = moq_open_config(&config); });
    opener.join();
    if (!opened) {
        return false;
    }
    client_ = opened;
    return start_runtime();
}

bool Moqumoqu::start_runtime() {
    esp_pthread_cfg_t cfg = esp_pthread_get_default_config();
    cfg.stack_size = RUNTIME_STACK_SIZE;
    cfg.thread_name = "moq_rt";
    esp_pthread_set_cfg(&cfg);
    runtime_ = std::thread([this]() { moq_run(client_); });
    return true;
}

bool Moqumoqu::subscribe(const char *ns, const char *track, MessageCallback callback) {
    if (!client_ || moq_subscribe(client_, ns, track) != MOQ_OK) {
        return false;
    }
    callback_ = callback;
    return true;
}

bool Moqumoqu::publish_track(const char *ns, const char *track) {
    return client_ && moq_publish_track(client_, ns, track) == MOQ_OK;
}

bool Moqumoqu::publish(const char *text) {
    return publish(reinterpret_cast<const uint8_t *>(text), std::strlen(text));
}

bool Moqumoqu::publish(const uint8_t *data, size_t length) {
    return client_ && moq_publish(client_, data, length) == MOQ_OK;
}

int Moqumoqu::update() {
    if (!client_) {
        return MOQ_ERROR;
    }
    size_t length = 0;
    int status = moq_poll(client_, message_, sizeof(message_), &length);
    if (status == MOQ_MESSAGE && callback_) {
        callback_(message_, length);
    }
    return status;
}

bool Moqumoqu::reconnect() {
    return client_ && moq_reconnect(client_) == MOQ_OK;
}

void Moqumoqu::stop() {
    if (client_) {
        moq_stop(client_);
    }
}

void Moqumoqu::close() {
    if (!client_) {
        return;
    }
    moq_stop(client_);
    if (runtime_.joinable()) {
        runtime_.join();
    }
    moq_close(client_);
    client_ = nullptr;
}

// The precompiled Rust archive contains unused esp-idf-hal I2C wrappers that
// reference the legacy IDF I2C driver. Arduino-ESP32 precompiles that legacy
// driver into libdriver.a, where a constructor aborts if the new I2C driver is
// also linked. Resolve those unused references here so the legacy object is
// never pulled into the sketch; M5Unified keeps using the new I2C driver.
extern "C" {
void *i2c_cmd_link_create(void) { return nullptr; }
void i2c_cmd_link_delete(void *) {}
int i2c_driver_delete(int) { return -1; }
int i2c_master_cmd_begin(int, void *, int) { return -1; }
int i2c_master_read(int, unsigned char *, int, int) { return -1; }
int i2c_master_start(void *) { return -1; }
int i2c_master_stop(void *) { return -1; }
int i2c_master_write(void *, const unsigned char *, int, int) { return -1; }
int i2c_master_write_byte(void *, unsigned char, int) { return -1; }
int i2c_slave_read_buffer(int, unsigned char *, int, int) { return -1; }
int i2c_slave_write_buffer(int, const unsigned char *, int, int) { return -1; }
}
