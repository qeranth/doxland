import { describe, expect, it } from "vitest";
import { ApiError, createClient } from "../src/client.ts";
import { SseParser, subscribe, validTopics, type VisibilitySource } from "../src/events.ts";

const TOKEN = "dxe_" + "A".repeat(43);

function tokenAnswer(): Response {
  return new Response(JSON.stringify({ token: TOKEN, expires_at: new Date(Date.now() + 600_000).toISOString(), topics: ["me"] }), {
    status: 201,
    headers: { "Content-Type": "application/json" },
  });
}

function stream(chunks: string[]): Response {
  const encoder = new TextEncoder();
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
      controller.close();
    },
  });
  return new Response(body, { status: 200, headers: { "Content-Type": "text/event-stream; charset=utf-8" } });
}

class Page implements VisibilitySource {
  hidden = false;
  private listener: (() => void) | null = null;
  addEventListener(_: "visibilitychange", listener: () => void): void {
    this.listener = listener;
  }
  removeEventListener(): void {
    this.listener = null;
  }
  set(hidden: boolean): void {
    this.hidden = hidden;
    this.listener?.();
  }
}

describe("SseParser", () => {
  it("joins frames split across chunks and line endings", () => {
    const parser = new SseParser();
    expect(parser.push("id: AQ\nevent: inbox.co")).toEqual([]);
    expect(parser.push('unt\ndata: {"messages":1}\r')).toEqual([]);
    expect(parser.push("\n\r\n")).toEqual([{ type: "inbox.count", data: '{"messages":1}', id: "AQ" }]);
    expect(parser.lastEventId).toBe("AQ");
  });

  it("ignores comments, unknown fields and frames without data", () => {
    const parser = new SseParser();
    expect(parser.push(": ka\n\nretry: 10\nevent: x\n\nfoo: bar\ndata\ndata: b\n\n")).toEqual([
      { type: "message", data: "\nb", id: null },
    ]);
  });

  it("keeps the last id and refuses ids with NUL", () => {
    const parser = new SseParser();
    parser.push("id: one\ndata: 1\n\n");
    parser.push("id: t\u0000wo\ndata: 2\n\n");
    expect(parser.lastEventId).toBe("one");
  });

  it("refuses an endless line", () => {
    const parser = new SseParser();
    expect(() => parser.push("data: " + "x".repeat((1 << 20) + 1))).toThrow(ApiError);
  });
});

describe("topics", () => {
  it("follow the limits of the stream", () => {
    expect(validTopics(["me", "live"])).toBe(true);
    expect(validTopics([])).toBe(false);
    expect(validTopics(["me", "me"])).toBe(false);
    expect(validTopics(["paste:bad"])).toBe(false);
    expect(validTopics(Array.from({ length: 9 }, (_, i) => "paste:" + String(i).padStart(12, "A")))).toBe(false);
  });
});

describe("subscribe", () => {
  it("dispatches events, resumes after bye with Last-Event-ID and stops on close", async () => {
    const seen: Array<{ url: string; headers: Headers }> = [];
    const answers: Response[] = [
      tokenAnswer(),
      stream([
        'event: ready\ndata: {"topics":["me"],"resumed":false,"server_time":"2026-11-11T00:00:00Z"}\n\n',
        ": ka\n\n",
        'id: AQAA\nevent: inbox.count\ndata: {"notifications":2}\n\n',
        'event: bye\ndata: {"retry_ms":500}\n\n',
      ]),
      stream([
        'event: ready\ndata: {"topics":["me"],"resumed":true}\n\n',
        'event: reset\ndata: {"topics":["me"]}\n\n',
      ]),
    ];
    const events: unknown[] = [];
    const sleeps: number[] = [];
    let resolveDone: () => void = () => {};
    const done = new Promise<void>((r) => {
      resolveDone = r;
    });
    const client = createClient({
      fetch: async (input, init) => {
        seen.push({ url: String(input), headers: new Headers(init?.headers) });
        const next = answers.shift();
        if (!next) {
          resolveDone();
          return new Promise<Response>(() => {});
        }
        return next;
      },
      sleep: async (ms) => void sleeps.push(ms),
      random: (bytes) => bytes.fill(0),
      csrf: () => "csrf",
    });
    const sub = subscribe(
      client,
      ["me"],
      {
        event: (type, data, id) => events.push([type, data, id]),
        ready: (info) => events.push(["ready", info.resumed]),
        reset: (topics) => events.push(["reset", topics]),
      },
      { visibility: null },
    );
    await done;
    sub.close();
    expect(sub.closed).toBe(true);
    expect(events).toEqual([
      ["ready", false],
      ["inbox.count", { notifications: 2 }, "AQAA"],
      ["ready", true],
      ["reset", ["me"]],
    ]);
    expect(seen[0]?.url).toBe("/api/v1/events/tokens");
    expect(seen[0]?.headers.get("X-CSRF-Token")).toBe("csrf");
    expect(seen[1]?.headers.get("Authorization")).toBe("Bearer " + TOKEN);
    expect(seen[1]?.headers.has("Last-Event-ID")).toBe(false);
    expect(seen[2]?.headers.get("Last-Event-ID")).toBe("AQAA");
    expect(sleeps[0]).toBe(500);
  });

  it("stops on topic_forbidden and reports it", async () => {
    const errors: ApiError[] = [];
    let finished: () => void = () => {};
    const ended = new Promise<void>((r) => {
      finished = r;
    });
    const client = createClient({
      fetch: async (input) =>
        String(input).endsWith("/tokens")
          ? tokenAnswer()
          : new Response(JSON.stringify({ error: { code: "topic_forbidden", message: "x" } }), {
              status: 403,
              headers: { "Content-Type": "application/json" },
            }),
      sleep: async () => {},
    });
    const sub = subscribe(client, ["staff"], { error: (e) => (errors.push(e), finished()) }, { visibility: null });
    await ended;
    await new Promise((r) => setTimeout(r, 0));
    expect(errors[0]?.code).toBe("topic_forbidden");
    expect(sub.closed).toBe(true);
  });

  it("waits while the page is hidden", async () => {
    const page = new Page();
    page.hidden = true;
    const urls: string[] = [];
    const client = createClient({
      fetch: async (input) => {
        urls.push(String(input));
        return String(input).endsWith("/tokens") ? tokenAnswer() : new Promise<Response>(() => {});
      },
      sleep: async () => {},
    });
    const sub = subscribe(client, ["live"], {}, { visibility: page });
    await new Promise((r) => setTimeout(r, 10));
    expect(urls).toEqual([]);
    page.set(false);
    await new Promise((r) => setTimeout(r, 10));
    expect(urls).toEqual(["/api/v1/events/tokens", "/api/v1/events"]);
    sub.close();
  });

  it("refuses invalid topics up front", () => {
    expect(() => subscribe(createClient(), ["nope"], {})).toThrow(ApiError);
  });
});
