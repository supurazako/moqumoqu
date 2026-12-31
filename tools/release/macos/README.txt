Moqumoqu local stack for macOS (Apple Silicon)
===============================================

Contents:
- relay       : local MOQT draft-22 demo relay
- vpl-bridge  : HTTP/WebSocket bridge for UIFlow2 and VPL demos

Quick start (run from this folder):
1. Terminal A:
   ./relay --bind 127.0.0.1:14434 --identity-dir ~/moqumoqu-relay
2. Terminal B:
   ./vpl-bridge --relay 127.0.0.1:14434 \
     --cert ~/moqumoqu-relay/relay-cert.der \
     --http-bind 0.0.0.0:9002
3. Check the bridge:
   curl http://127.0.0.1:9002/health

The relay listens on loopback only. The bridge HTTP listener is open by
default for local LAN demos; for a shared LAN add `--token <token>` and enter
the same token in the UIFlow2 `connect bridge` block. Do not expose the bridge
to the internet.

If macOS blocks a downloaded executable, allow it in System Settings >
Privacy & Security, or remove the quarantine attribute:
  xattr -d com.apple.quarantine ./relay
  xattr -d com.apple.quarantine ./vpl-bridge

Tested target: macOS arm64 (Apple Silicon).
Source and documentation: https://github.com/supurazako/moqumoqu
