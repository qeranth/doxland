import { describe, expect, it } from "vitest";
import { ApiError, base64url, createClient, expand, queryString } from "../src/client.ts";

interface Seen {
  readonly url: string;
  readonly method: string;
  readonly headers: Headers;
  readonly body: string | null;
}

function json(status: number, body: unknown, headers: Record<string, string> = {}): Response {
  return new Response(body === null ? null : JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", "X-Request-Id": "req-0123456789", ...headers },
  });
}

function fake(answers: Array<Response | Error>): { fetch: typeof fetch; seen: Seen[] } {
  const seen: Seen[] = [];
  const fetchImpl: typeof fetch = async (input, init) => {
    seen.push({
      url: String(input),
      method: init?.method ?? "GET",
      headers: new Headers(init?.headers),
      body: typeof init?.body === "string" ? init.body : null,
    });
    const next = answers.shift();
    if (next === undefined) throw new Error("no answer left");
    if (next instanceof Error) throw next;
    return next;
  };
  return { fetch: fetchImpl, seen };
}

const counter = (): ((bytes: Uint8Array<ArrayBuffer>) => Uint8Array<ArrayBuffer>) => {
  let n = 0;
  return (bytes) => {
    for (let i = 0; i < bytes.length; i++) bytes[i] = (n + i) & 0xff;
    n += 1;
    return bytes;
  };
};

const noSleep = async (): Promise<void> => {};
const paste = { id: "AbCdEf123456", title: "t" };

describe("paths and queries", () => {
  it("expands and encodes path parameters", () => {
    expect(expand("/api/v1/pastes/{id}/diff/{a}/{b}", { id: "Ab/1", a: 1, b: 2 })).toBe("/api/v1/pastes/Ab%2F1/diff/1/2");
    expect(() => expand("/api/v1/pastes/{id}", {})).toThrow(ApiError);
  });

  it("writes only scalar query values and skips empty ones", () => {
    expect(queryString({ limit: 2, after: undefined, kind: "text" })).toBe("?limit=2&kind=text");
    expect(queryString({})).toBe("");
    expect(() => queryString({ bad: { nested: true } })).toThrow(ApiError);
  });

  it("encodes keys as base64url without padding", () => {
    expect(base64url(new Uint8Array([251, 255, 0]))).toBe("-_8A");
  });

  it("maps the base onto the v1 prefix", () => {
    const client = createClient({ base: "https://doxland.test/api/v1/" });
    expect(client.url("/api/v1/pastes/{id}", { id: "AbCdEf123456" }, { limit: 1 })).toBe(
      "https://doxland.test/api/v1/pastes/AbCdEf123456?limit=1",
    );
  });
});

describe("idempotent creates", () => {
  it("send one fresh key and keep it across retries", async () => {
    const { fetch, seen } = fake([
      json(503, { error: { code: "service_unavailable", message: "x", request_id: "req-0123456789" } }, { "Retry-After": "1" }),
      new TypeError("network down"),
      json(201, { paste }, { "Idempotency-Replayed": "true" }),
    ]);
    const sleeps: number[] = [];
    const client = createClient({ fetch, random: counter(), sleep: async (ms) => void sleeps.push(ms) });
    const result = await client.post("/api/v1/pastes", { body: { content: "hello" } as never });
    expect(result.status).toBe(201);
    expect(result.replayed).toBe(true);
    const keys = seen.map((s) => s.headers.get("Idempotency-Key"));
    expect(keys[0]).toMatch(/^[A-Za-z0-9_-]{22}$/);
    expect(new Set(keys).size).toBe(1);
    expect(sleeps[0]).toBe(1000);
    expect(seen.every((s) => s.headers.get("Content-Type") === "application/json")).toBe(true);
  });

  it("retry on idempotency_in_progress and stop at the retry budget", async () => {
    const busy = (): Response =>
      json(409, { error: { code: "idempotency_in_progress", message: "x", request_id: "req-0123456789" } }, { "Retry-After": "1" });
    const { fetch, seen } = fake([busy(), busy(), busy()]);
    const client = createClient({ fetch, retries: 2, sleep: noSleep });
    await expect(client.post("/api/v1/pastes", { body: { content: "x" } as never })).rejects.toMatchObject({
      status: 409,
      code: "idempotency_in_progress",
      retryAfter: 1,
    });
    expect(seen).toHaveLength(3);
  });

  it("never retries a plain write", async () => {
    const { fetch, seen } = fake([json(503, { error: { code: "service_unavailable", message: "x" } })]);
    const client = createClient({ fetch, sleep: noSleep });
    await expect(client.delete("/api/v1/pastes/{id}", { path: { id: "AbCdEf123456" } })).rejects.toBeInstanceOf(ApiError);
    expect(seen).toHaveLength(1);
    expect(seen[0]?.headers.has("Idempotency-Key")).toBe(false);
  });

  it("refuses to wait longer than 30 seconds", async () => {
    const { fetch, seen } = fake([json(503, { error: { code: "service_unavailable", message: "x" } }, { "Retry-After": "120" })]);
    const client = createClient({ fetch, sleep: noSleep });
    await expect(client.get("/api/v1/health", {})).rejects.toMatchObject({ status: 503, retryAfter: 120 });
    expect(seen).toHaveLength(1);
  });
});

describe("validators", () => {
  it("send If-None-Match and reuse the cached body on 304", async () => {
    const etag = '"AAAAAAAAAAAAAAAAAAAAAA"';
    const { fetch, seen } = fake([json(200, { paste }, { ETag: etag }), new Response(null, { status: 304, headers: { ETag: etag } })]);
    const client = createClient({ fetch, sleep: noSleep });
    const first = await client.get("/api/v1/pastes/{id}", { path: { id: "AbCdEf123456" } });
    const second = await client.get("/api/v1/pastes/{id}", { path: { id: "AbCdEf123456" } });
    expect(seen[0]?.headers.has("If-None-Match")).toBe(false);
    expect(seen[1]?.headers.get("If-None-Match")).toBe(etag);
    expect(second.fromCache).toBe(true);
    expect(second.data).toEqual(first.data);
  });

  it("do not keep validators for operations without etag caching", async () => {
    const { fetch, seen } = fake([json(200, { ok: true }, { ETag: '"x"' }), json(200, { ok: true }, { ETag: '"x"' })]);
    const client = createClient({ fetch });
    await client.get("/api/v1/health", {});
    await client.get("/api/v1/health", {});
    expect(seen[1]?.headers.has("If-None-Match")).toBe(false);
  });
});

describe("errors", () => {
  it("map the envelope", async () => {
    const { fetch } = fake([
      json(422, {
        error: { code: "validation_failed", message: "x", fields: { title: ["too_long"] }, request_id: "req-abcdefgh01" },
      }),
    ]);
    const client = createClient({ fetch });
    const error = await client.post("/api/v1/pastes", { body: { content: "x" } as never }).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(ApiError);
    expect(error).toMatchObject({ status: 422, code: "validation_failed", requestId: "req-abcdefgh01", fields: { title: ["too_long"] } });
  });

  it("name a status without an envelope", async () => {
    const { fetch } = fake([new Response("oops", { status: 502, headers: { "Content-Type": "text/plain", "X-Request-Id": "req-zzzzzzzz" } })]);
    const client = createClient({ fetch, retries: 0 });
    await expect(client.get("/api/v1/health", {})).rejects.toMatchObject({ status: 502, code: "http_502", requestId: "req-zzzzzzzz" });
  });

  it("report network failures after the retries", async () => {
    const { fetch, seen } = fake([new TypeError("a"), new TypeError("b")]);
    const client = createClient({ fetch, retries: 1, sleep: noSleep });
    await expect(client.get("/api/v1/health", {})).rejects.toMatchObject({ status: 0, code: "network" });
    expect(seen).toHaveLength(2);
  });

  it("repeat once after a confirmed step-up with the same key", async () => {
    const { fetch, seen } = fake([
      json(403, { error: { code: "step_up_required", message: "x", reason: "reauth" } }),
      json(201, { paste }),
    ]);
    const reasons: string[] = [];
    const client = createClient({
      fetch,
      onStepUp: async (reason) => {
        reasons.push(reason);
        return true;
      },
    });
    await client.post("/api/v1/pastes", { body: { content: "x" } as never });
    expect(reasons).toEqual(["reauth"]);
    expect(seen[0]?.headers.get("Idempotency-Key")).toBe(seen[1]?.headers.get("Idempotency-Key"));
  });
});

describe("cross-site protection", () => {
  it("sends the CSRF token on unsafe methods only", async () => {
    const { fetch, seen } = fake([json(200, { ok: true }), json(201, { paste }), json(204, null)]);
    const client = createClient({ fetch, csrf: () => "csrf-token-value" });
    await client.get("/api/v1/health", {});
    await client.post("/api/v1/pastes", { body: { content: "x" } as never });
    await client.delete("/api/v1/pastes/{id}", { path: { id: "AbCdEf123456" } });
    expect(seen.map((s) => s.headers.get("X-CSRF-Token"))).toEqual([null, "csrf-token-value", "csrf-token-value"]);
  });

  it("drops a caller's CSRF header on reads", async () => {
    const { fetch, seen } = fake([json(200, { ok: true })]);
    const client = createClient({ fetch, csrf: () => "t" });
    await client.get("/api/v1/health", { headers: { "X-CSRF-Token": "leak" } });
    expect(seen[0]?.headers.has("X-CSRF-Token")).toBe(false);
  });

  it("rejects an operation the document does not have", async () => {
    const client = createClient({ fetch: fake([]).fetch });
    await expect(client.put("/api/v1/health" as never, {} as never)).rejects.toMatchObject({ code: "unknown_operation" });
  });
});
