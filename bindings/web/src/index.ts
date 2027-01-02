export type {
  ConnectionState,
  MessageListener,
  MoqumoquMessage,
  StatusListener,
} from "./types.js";

// L0 app API.
export type {
  ChannelListener,
  ChannelMessage,
  ChannelOptions,
  MoqumoquOptions,
} from "./app.js";
export { MoqumoquChannel, MoqumoquClient, connect } from "./app.js";

// L1 MOQT API.
export type {
  MoqtSessionOptions,
  ServerCertificateHash,
} from "./webtransport.js";
export {
  MoqtSession,
  connectMoqt,
  sha256CertificateHash,
} from "./webtransport.js";

// Legacy vpl-bridge compatibility path.
export type { BridgeClientOptions, PublishAck } from "./bridge.js";
export { BridgeClient, connectBridge } from "./bridge.js";
