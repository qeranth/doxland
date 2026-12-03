import { ApiError, type Client, errorFrom, retryAfterMs } from "./client.ts";

export interface SseFrame {
  readonly type: string;
  readonly data: string;
  readonly id: string | null;
}

const MAX_LINE = 1 << 20;
const MAX_TOPICS = 16;
const TOKEN_MARGIN_MS = 30_000;
const MIN_BACKOFF_MS = 1_000;
const MAX_BACKOFF_MS = 30_000;
const BYE_JITTER_MS = 1_000;
const TOPIC = /^(me|live|staff|paste:[0-9A-Za-z]{12}|device:[0-9a-f-]{36})$/;

export class SseParser {
  private buffer = "";
  private data: string[] = [];
  private type = "";
  private lastId: string | null = null;
  private pendingCr = false;

  get lastEventId(): string | null {
    return this.lastId;
  }

  push(chunk: string): SseFrame[] {
    let text = chunk;
    if (this.pendingCr && text.startsWith("\n")) text = text.slice(1);
    this.pendingCr = false;
    this.buffer += text;
    const frames: SseFrame[] = [];
    for (;;) {
      const match = /\r\n|\r|\n/.exec(this.buffer);
      if (!match) break;
      if (match[0] === "\r" && match.index === this.buffer.length - 1) {
        this.pendingCr = true;
      }
      const line = this.buffer.slice(0, match.index);
      this.buffer = this.buffer.slice(match.index + match[0].length);
      const frame = this.line(line);
      if (frame) frames.push(frame);
    }
    if (this.buffer.length > MAX_LINE) {
      this.buffer = "";
      throw new ApiError(0, "stream_line_too_long");
    }
    return frames;
  }

  private line(line: string): SseFrame | null {
    if (line === "") {
      const data = this.data.join("\n");
      const type = this.type || "message";
      const hadData = this.data.length > 0;
      this.data = [];
      this.type = "";
      return hadData ? { type, data, id: this.lastId } : null;
    }
    if (line.startsWith(":")) return null;
    const colon = line.indexOf(":");
    const field = colon === -1 ? line : line.slice(0, colon);
    let value = colon === -1 ? "" : line.slice(colon + 1);
    if (value.startsWith(" ")) value = value.slice(1);
    switch (field) {
      case "data":
        this.data.push(value);
        break;
      case "event":
        this.type = value;
        break;
      case "id":
        if (!value.includes("\u0000")) this.lastId = value === "" ? null : value;
        break;
      default:
        break;
    }
    return null;
  }
}

export interface ReadyInfo {
  readonly topics: readonly string[];
  readonly resumed: boolean;
  readonly serverTime: string | null;
}

export interface EventHandlers {
  readonly event?: (type: string, data: unknown, id: string | null) => void;
  readonly ready?: (info: ReadyInfo) => void;
  readonly reset?: (topics: readonly string[]) => void;
  readonly closed?: (topic: string, reason: string) => void;
  readonly error?: (error: ApiError) => void;
}

export interface Subscription {
  close(): void;
  readonly closed: boolean;
}

export interface SubscribeOptions {
  readonly lastEventId?: string;
  readonly visibility?: VisibilitySource | null;
}

export interface VisibilitySource {
  readonly hidden: boolean;
  addEventListener(type: "visibilitychange", listener: () => void): void;
  removeEventListener(type: "visibilitychange", listener: () => void): void;
}

interface Token {
  readonly token: string;
  readonly expiresAt: number;
}

function parseJson(text: string): unknown {
  try {
    return JSON.parse(text) as unknown;
  } catch {
    return null;
  }
}

function record(value: unknown): Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? (value as Record<string, unknown>) : {};
}

function strings(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((v): v is string => typeof v === "string") : [];
}

function defaultVisibility(): VisibilitySource | null {
  return typeof document === "undefined" ? null : document;
}

export function validTopics(topics: readonly string[]): boolean {
  if (topics.length === 0 || topics.length > MAX_TOPICS || new Set(topics).size !== topics.length) return false;
  const pastes = topics.filter((t) => t.startsWith("paste:")).length;
  const devices = topics.filter((t) => t.startsWith("device:")).length;
  return pastes <= 8 && devices <= 4 && topics.every((t) => TOPIC.test(t));
}

class Stream implements Subscription {
  private stopped = false;
  private controller: AbortController | null = null;
  private token: Token | null = null;
  private failures = 0;
  private lastId: string | null;
  private wake: (() => void) | null = null;
  private readonly visibility: VisibilitySource | null;
  private readonly onVisibility = (): void => {
    if (this.visibility?.hidden) this.controller?.abort();
    else this.wake?.();
  };

  constructor(
    private readonly client: Client,
    private readonly topics: readonly string[],
    private readonly handlers: EventHandlers,
    options: SubscribeOptions,
  ) {
    this.lastId = options.lastEventId ?? null;
    this.visibility = options.visibility === undefined ? defaultVisibility() : options.visibility;
    this.visibility?.addEventListener("visibilitychange", this.onVisibility);
    void this.loop();
  }

  get closed(): boolean {
    return this.stopped;
  }

  close(): void {
    if (this.stopped) return;
    this.stopped = true;
    this.visibility?.removeEventListener("visibilitychange", this.onVisibility);
    this.controller?.abort();
    this.wake?.();
  }

  private async loop(): Promise<void> {
    while (!this.stopped) {
      if (this.visibility?.hidden) {
        await this.until(() => !this.visibility?.hidden);
        continue;
      }
      const wait = await this.connect();
      if (this.stopped || wait === null) break;
      await this.pause(wait);
    }
    this.stopped = true;
    this.visibility?.removeEventListener("visibilitychange", this.onVisibility);
  }

  private until(ready: () => boolean): Promise<void> {
    return new Promise((resolve) => {
      this.wake = () => {
        if (ready() || this.stopped) {
          this.wake = null;
          resolve();
        }
      };
    });
  }

  private async pause(ms: number): Promise<void> {
    await Promise.race([this.client.sleep(ms), this.until(() => this.stopped)]);
    this.wake = null;
  }

  private backoff(): number {
    this.failures = Math.min(this.failures + 1, 6);
    return Math.min(MAX_BACKOFF_MS, MIN_BACKOFF_MS * 2 ** (this.failures - 1)) + this.client.jitter(MIN_BACKOFF_MS);
  }

  private async mint(): Promise<Token> {
    if (this.token && this.token.expiresAt - Date.now() > TOKEN_MARGIN_MS) return this.token;
    const result = await this.client.raw<unknown>(
      { method: "POST", template: "/api/v1/events/tokens", body: { topics: this.topics } },
      { idempotent: false, cache: "none" },
    );
    const data = record(result.data);
    const token = typeof data["token"] === "string" ? data["token"] : "";
    const expires = typeof data["expires_at"] === "string" ? Date.parse(data["expires_at"]) : Number.NaN;
    if (!/^dxe_[A-Za-z0-9_-]{43}$/.test(token) || Number.isNaN(expires)) throw new ApiError(502, "invalid_event_token");
    this.token = { token, expiresAt: expires };
    return this.token;
  }

  private async connect(): Promise<number | null> {
    let token: Token;
    try {
      token = await this.mint();
    } catch (error) {
      const failure = error instanceof ApiError ? error : new ApiError(0, "network");
      this.handlers.error?.(failure);
      if (failure.status === 403 || failure.status === 404) return null;
      return failure.retryAfter !== null ? Math.min(failure.retryAfter * 1000, MAX_BACKOFF_MS) : this.backoff();
    }
    const controller = new AbortController();
    this.controller = controller;
    const headers = new Headers({ Accept: "text/event-stream", Authorization: "Bearer " + token.token });
    if (this.lastId !== null) headers.set("Last-Event-ID", this.lastId);
    let response: Response;
    try {
      response = await this.client.transport(this.client.url("/api/v1/events"), {
        method: "GET",
        headers,
        credentials: "omit",
        cache: "no-store",
        redirect: "error",
        signal: controller.signal,
      });
    } catch {
      return this.stopped ? null : this.backoff();
    }
    if (response.status === 401) {
      this.token = null;
      await response.body?.cancel();
      return this.backoff();
    }
    if (!response.ok || !response.body) {
      const body = parseJson(await response.text());
      const error = errorFrom(response.status, body, response.headers);
      this.handlers.error?.(error);
      if (response.status === 403 || response.status === 404) return null;
      const wait = retryAfterMs(response.headers.get("Retry-After"));
      return wait !== null ? Math.min(wait, MAX_BACKOFF_MS) : this.backoff();
    }
    return this.read(response.body, controller);
  }

  private async read(body: ReadableStream<Uint8Array>, controller: AbortController): Promise<number | null> {
    const reader = body.getReader();
    const decoder = new TextDecoder("utf-8");
    const parser = new SseParser();
    let bye: number | null = null;
    try {
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        for (const frame of parser.push(decoder.decode(value, { stream: true }))) {
          this.lastId = frame.id ?? this.lastId;
          const wait = this.dispatch(frame);
          if (wait !== undefined) {
            bye = wait;
            controller.abort();
          }
        }
        if (bye !== null) break;
      }
    } catch (error) {
      if (error instanceof ApiError) this.handlers.error?.(error);
    } finally {
      reader.releaseLock();
    }
    if (this.stopped) return null;
    if (bye !== null) {
      this.failures = 0;
      return bye + this.client.jitter(BYE_JITTER_MS);
    }
    return this.backoff();
  }

  private dispatch(frame: SseFrame): number | undefined {
    const data = parseJson(frame.data);
    const fields = record(data);
    switch (frame.type) {
      case "ready":
        this.failures = 0;
        this.handlers.ready?.({
          topics: strings(fields["topics"]),
          resumed: fields["resumed"] === true,
          serverTime: typeof fields["server_time"] === "string" ? fields["server_time"] : null,
        });
        return undefined;
      case "reset":
        this.handlers.reset?.(strings(fields["topics"]));
        return undefined;
      case "topic_closed":
        this.handlers.closed?.(String(fields["topic"] ?? ""), String(fields["reason"] ?? ""));
        return undefined;
      case "bye": {
        const retry = fields["retry_ms"];
        return typeof retry === "number" && Number.isFinite(retry) && retry >= 0 ? Math.min(retry, MAX_BACKOFF_MS) : MIN_BACKOFF_MS;
      }
      default:
        this.handlers.event?.(frame.type, data, frame.id);
        return undefined;
    }
  }
}

export function subscribe(
  client: Client,
  topics: readonly string[],
  handlers: EventHandlers,
  options: SubscribeOptions = {},
): Subscription {
  if (!validTopics(topics)) throw new ApiError(0, "invalid_topics");
  return new Stream(client, [...topics], handlers, options);
}
