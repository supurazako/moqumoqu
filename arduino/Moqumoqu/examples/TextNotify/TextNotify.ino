#include <M5Unified.h>
#include <Moqumoqu.h>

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
    M5.update();
    M5.Display.setTextSize(2);
    if (M5.BtnA.isPressed()) {
        if (Moqumoqu::erase_config()) {
            M5.Display.println("NVS cleared");
            M5.Display.println("USB provisioning mode");
            M5.Display.println("tools/provision.html");
        } else {
            M5.Display.println("NVS erase failed");
        }
    } else {
        M5.Display.println("MOQT Arduino");
    }
    // Call begin() before Serial.begin(): if NVS is empty, begin() uses the
    // board's provisioning console (UART0 on Basic, USB Serial/JTAG on Tab5).
    if (!moq.begin()) {
        Serial.begin(115200);
        Serial.println("Moqumoqu open failed; provision Wi-Fi/relay NVS first");
        M5.Display.println("open failed");
        return;
    }
    Serial.begin(115200);
    M5.Display.println("Connected");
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
