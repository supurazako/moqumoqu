import type { IncomingMessage, ServerResponse } from "node:http";

export interface Lesson {
  readonly path: string;
  readonly apiPrefix: string;
  readonly page: string;
  ensureStarted(): Promise<void>;
  handleApi(
    request: IncomingMessage,
    response: ServerResponse,
    pathname: string,
  ): Promise<boolean>;
  stop(): void;
}
