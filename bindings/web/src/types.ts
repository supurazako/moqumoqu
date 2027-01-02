export type ConnectionState =
  | "connecting"
  | "connected"
  | "disconnected"
  | "error";

export interface MoqumoquMessage {
  namespace: string;
  track: string;
  text: string;
  /** Raw Object payload bytes when provided by the transport (WebTransport path). */
  bytes?: Uint8Array;
  /** MOQT group ID when the transport provides one (WebTransport path). */
  groupId?: bigint;
}

export type MessageListener = (message: MoqumoquMessage) => void;
export type StatusListener = (state: ConnectionState) => void;
