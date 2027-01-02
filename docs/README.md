# Documentation

Start with the root [README](../README.md) to choose an entry point.

## Guides

User-facing setup and usage instructions:

- [Guides index](guides/README.md)
- [Arduino library](../arduino/Moqumoqu/README.md)
- [Local TypeScript playground](../apps/playground/README.md)
- [Browser WebTransport SDK](../bindings/web/README.md)
- [Personal web stream example](../examples/personal-web/README.md)
- [Share a stream over the internet](guides/share.md)
- [Live video example](../examples/live-video/README.md)
- [Moqumoqu Studio](../apps/studio/README.md)
- [Local relay and host tools](guides/relay.md)
- [VPL and UIFlow2 host bridge](guides/vpl-and-uiflow.md)

## Design

Current design records and status:

- [Security model](design/security-model.md): threat model, profiles, limits
  and deployment scope.
- [Compatibility](design/compatibility.md): MOQT draft-22 feature coverage
  compared with the reference client.
- [Conformance](design/conformance.md): wire-format audit, tests and known
  gaps.
- [Local relay design](design/relay-design.md): relay architecture and
  milestones.
- [M5Stack C++ integration](design/m5stack-cpp.md): hardware validation and
  Arduino packaging notes.

## Research

Historical investigation notes and milestone logs. They record decisions at
the time and may mention the private `moqumoqu-demos` checkout or older paths;
use the design documents and component READMEs for current behavior.

- [M5Stack roadmap](research/m5stack-roadmap.md)
- [Provisioning DX notes](research/provisioning-dx.md)
- [M5Stack library DX and VPL research](research/vpl-and-m5stack-dx.md)
- [VPL app-builder prior art and Studio direction](research/vpl-studio-prior-art.md)
- [UIFlow integration investigation](research/uiflow-integration.md)
- [WebTransport and 0-RTT investigation](research/transport-investigation.md)
- Relay milestones: [M1 goal](research/relay-goal.md),
  [M6](research/relay-m6.md), [M7](research/relay-m7.md),
  [M8](research/relay-m8.md), [M9](research/relay-m9.md),
  [M10](research/relay-m10.md), [M11](research/relay-m11.md),
  [M12](research/relay-m12.md), [M13](research/relay-m13.md),
  [M14](research/relay-m14.md), [M15](research/relay-m15.md),
  [M16](research/relay-m16.md)
