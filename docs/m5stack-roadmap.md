# M5Stack roadmap

- [x] Publish and subscribe to MOQT text tracks on M5Stack Basic.
- [x] Prototype Rust and M5Unified integration on Basic.
- [x] Send Blockly commands to Tab5 through a PC bridge.
- [x] Subscribe from a C++ app on Basic using a Rust static library.
- [x] Publish from a C++ app on Basic and receive it on a PC.
- [x] Reconnect the C++ client and close it cleanly on Basic.
- [x] Run Tokio alongside the C++ loop with a bounded receive queue on Basic.
- [x] Prototype `Moqumoqu.h` (`begin`, `subscribe`, `publish`, `update`) on Basic.
- [x] Verify M5Unified text display and notification tone on Basic.
- [x] Check repeated reconnect memory stability on Basic.
- [x] Validate the C++ static library and `Moqumoqu.h` on Tab5.
- [x] Compare Basic and Tab5 with the same C++ probe (latency, queue
  overflow, heap and stack headroom).
- [x] Compare Rust-only and C++-led probes on Basic and Tab5.
- [ ] Package an Arduino library that works without a Rust toolchain.
- [ ] Extend visual programming support to Basic.

Plans may change. What would you build with MOQT on M5Stack?
