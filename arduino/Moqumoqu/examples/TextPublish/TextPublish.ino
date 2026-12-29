#include <M5Unified.h>
#include <Moqumoqu.h>

static Moqumoqu moq;
static bool ready = false;

static void publish(const char *text) {
    bool ok = moq.publish(text);
    Serial.printf("Moqumoqu publish %s: %s\n", ok ? "ok" : "failed", text);
}

void setup() {
    M5.begin();
    M5.Display.setTextSize(2);
    M5.Display.println("MOQT Publish");

    // Call begin() before Serial.begin(): if NVS is empty, begin() uses the
    // board's provisioning console (UART0 on Basic, USB Serial/JTAG on Tab5).
    if (!moq.begin()) {
        Serial.begin(115200);
        Serial.println("Moqumoqu open failed; provision Wi-Fi/relay NVS first");
        M5.Display.println("open failed");
        return;
    }
    Serial.begin(115200);
    ready = true;
    M5.Display.println("Connected");
    if (!moq.publish_track("demo", "button")) {
        Serial.println("Moqumoqu publish track failed");
        M5.Display.println("publish track failed");
        return;
    }
    publish("boot from Arduino");
    M5.Display.println("Press A to publish");
}

void loop() {
    if (!ready) {
        delay(100);
        return;
    }
    M5.update();
    int status = moq.update();
    if (status == MOQ_ERROR) {
        M5.Display.println("Disconnected");
        while (!moq.reconnect()) {
            delay(1000);
        }
        M5.Display.println("Reconnected");
        publish("reconnected from Arduino");
    } else if (status == MOQ_OVERFLOW) {
        M5.Display.println("Queue overflow");
    }
    if (M5.BtnA.wasClicked()) {
        M5.Display.println("Publishing...");
        publish("button A pressed");
    }
    delay(10);
}
