#include <M5Unified.h>
#include <Moqumoqu.h>
#include "MoqumoquConfig.h"

static Moqumoqu moq;

static void onMessage(const uint8_t *data, size_t length) {
    Serial.printf("Moqumoqu received %u bytes\n", unsigned(length));
    M5.Display.fillScreen(TFT_BLACK);
    M5.Display.setTextColor(TFT_WHITE, TFT_BLACK);
    M5.Display.setCursor(0, 0);
    M5.Display.setTextSize(2);
    M5.Display.write(data, length);
    M5.Display.println();
    M5.Speaker.tone(1000, 100);
}

void setup() {
    M5.begin();
    M5.Display.setTextSize(2);
    M5.Display.println("MOQT Arduino");

    static const MoqConfig config = {
        MOQ_WIFI_SSID,
        MOQ_WIFI_PASSWORD,
        MOQ_RELAY_ADDR,
        MOQ_RELAY_CERT_DER,
        MOQ_RELAY_CERT_DER_LEN,
    };
    if (!moq.begin(config)) {
        Serial.begin(115200);
        Serial.println("Moqumoqu open failed");
        M5.Display.println("open failed");
        return;
    }
    Serial.begin(115200);
    if (!moq.subscribe("demo", "message", onMessage)) {
        Serial.println("Moqumoqu subscribe failed");
        return;
    }
    if (!moq.publish_track("demo", "button")) {
        Serial.println("Moqumoqu publish track failed");
        return;
    }
    moq.publish("boot from Arduino");
}

void loop() {
    M5.update();
    int status = moq.update();
    if (status == MOQ_ERROR) {
        M5.Display.println("Disconnected");
        while (!moq.reconnect()) {
            delay(1000);
        }
        M5.Display.println("Reconnected");
        moq.publish("reconnected from Arduino");
    } else if (status == MOQ_OVERFLOW) {
        M5.Display.println("Queue overflow");
    }
    if (status != MOQ_MESSAGE) {
        delay(10);
    }
}
