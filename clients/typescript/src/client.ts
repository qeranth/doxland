import type { operations as Schema, paths } from "./schema.ts";
import { type HttpMethod, type OperationId, type OperationMeta, operations } from "./operations.ts";

export type Method = "get" | "head" | "post" | "put" | "patch" | "delete";

type Params<O, K extends "path" | "query"> = O extends { readonly parameters: infer P }
  ? P extends { readonly [Q in K]: infer V }
    ? V
    : P extends { readonly [Q in K]?: infer V }
      ? V
      : never
  : never;

type PathPart<O> = [Params<O, "path">] extends [never] ? { readonly path?: undefined } : { readonly path: Params<O, "path"> };
type QueryPart<O> = [Params<O, "query">] extends [never]
  ? { readonly query?: undefined }
  : { readonly query?: Params<O, "query"> };
type BodyPart<O> = O extends { readonly requestBody: { readonly content: { readonly "application/json": infer B } } }
  ? { readonly body: B }
  : O extends { readonly requestBody?: { readonly content: { readonly "application/json": infer B } } }
    ? { readonly body?: B }
    : { readonly body?: undefined };

export interface CallOptions {
  readonly headers?: Readonly<Record<string, string>>;
  readonly signal?: AbortSignal;
  readonly idempotencyKey?: string;
  readonly ifMatch?: string;
}

export type Init<O> = PathPart<O> & QueryPart<O> & BodyPart<O> & CallOptions;

type JsonOf<R> = R extends { readonly content: { readonly "application/json": infer J } } ? J : null;
type Success<R> = { [K in keyof R]: K extends 200 | 201 | 202 | 203 ? JsonOf<R[K]> : K extends 204 ? null : never }[keyof R];
export type Data<O> = O extends { readonly responses: infer R } ? Success<R> : never;

type OperationAt<P extends keyof paths, M extends Method> = NonNullable<paths[P][M]>;

export interface Result<T> {
  readonly data: T;
  readonly status: number;
  readonly headers: Headers;
  readonly etag: string | null;
  readonly fromCache: boolean;
  readonly replayed: boolean;
  readonly requestId: string | null;
}

export type StepUpReason = "reauth" | "two_factor";

export interface ClientOptions {
  readonly base?: string;
  readonly csrf?: () => string | null | undefined;
  readonly token?: string;
  readonly fetch?: typeof fetch;
  readonly retries?: number;
  readonly onStepUp?: (reason: StepUpReason) => Promise<boolean>;
  readonly random?: (bytes: Uint8Array<ArrayBuffer>) => Uint8Array<ArrayBuffer>;
  readonly sleep?: (ms: number) => Promise<void>;
  readonly cacheEntries?: number;
}

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly fields: Readonly<Record<string, readonly string[]>> | null;
  readonly retryAfter: number | null;
  readonly requestId: string | null;
  readonly reason: string | null;

  constructor(status: number, code: string, details: Partial<Pick<ApiError, "fields" | "retryAfter" | "requestId" | "reason">> = {}) {
    super(`${status} ${code}`);
    this.name = "ApiError";
    this.status = status;
    this.code = code;
    this.fields = details.fields ?? null;
    this.retryAfter = details.retryAfter ?? null;
    this.requestId = details.requestId ?? null;
    this.reason = details.reason ?? null;
  }
}

export interface RawRequest {
  readonly method: Uppercase<Method>;
  readonly template: string;
  readonly path?: Readonly<Record<string, string | number>> | undefined;
  readonly query?: Readonly<Record<string, unknown>> | undefined;
  readonly body?: unknown;
  readonly options?: CallOptions | undefined;
}

export const API_PREFIX = "/api/v1";
const MAX_RETRY_AFTER_MS = 30_000;
const DEFAULT_RETRIES = 3;
const DEFAULT_CACHE_ENTRIES = 256;
const UNSAFE = new Set<string>(["POST", "PUT", "PATCH", "DELETE"]);
const PATH_PARAM = /\{([a-z][a-z0-9_]*)\}/g;

const byRoute = new Map<string, OperationMeta>(
  Object.values(operations).map((meta: OperationMeta) => [`${meta.method} ${meta.path}`, meta]),
);

export function base64url(bytes: Uint8Array): string {
  let binary = "";
  for (const b of bytes) binary += String.fromCharCode(b);
  return btoa(binary).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
}

function defaultRandom(bytes: Uint8Array<ArrayBuffer>): Uint8Array<ArrayBuffer> {
  return crypto.getRandomValues(bytes);
}

function defaultSleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

export function retryAfterMs(value: string | null): number | null {
  if (value === null || !/^[0-9]{1,6}$/.test(value.trim())) return null;
  return Number(value.trim()) * 1000;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function fieldsOf(value: unknown): Record<string, readonly string[]> | null {
  if (!isRecord(value)) return null;
  const out: Record<string, readonly string[]> = {};
  for (const [name, list] of Object.entries(value)) {
    if (Array.isArray(list)) out[name] = list.filter((v): v is string => typeof v === "string");
  }
  return out;
}

export function errorFrom(status: number, body: unknown, headers: Headers): ApiError {
  const envelope = isRecord(body) && isRecord(body["error"]) ? body["error"] : {};
  const code = typeof envelope["code"] === "string" ? envelope["code"] : status === 0 ? "network" : "http_" + String(status);
  const headerMs = retryAfterMs(headers.get("Retry-After"));
  const retryAfter = typeof envelope["retry_after"] === "number" ? envelope["retry_after"] : headerMs === null ? null : headerMs / 1000;
  return new ApiError(status, code, {
    fields: fieldsOf(envelope["fields"]),
    retryAfter,
    requestId: typeof envelope["request_id"] === "string" ? envelope["request_id"] : headers.get("X-Request-Id"),
    reason: typeof envelope["reason"] === "string" ? envelope["reason"] : null,
  });
}

export function expand(template: string, params: Readonly<Record<string, string | number>> | undefined): string {
  return template.replace(PATH_PARAM, (_, name: string) => {
    const value = params?.[name];
    if (value === undefined || String(value) === "") throw new ApiError(0, "missing_path_parameter", { reason: name });
    return encodeURIComponent(String(value));
  });
}

export function queryString(query: Readonly<Record<string, unknown>> | undefined): string {
  if (!query) return "";
  const search = new URLSearchParams();
  for (const [name, value] of Object.entries(query)) {
    if (value === undefined || value === null) continue;
    if (typeof value !== "string" && typeof value !== "number" && typeof value !== "boolean") {
      throw new ApiError(0, "invalid_query_parameter", { reason: name });
    }
    search.append(name, String(value));
  }
  const text = search.toString();
  return text === "" ? "" : "?" + text;
}

class ValidatorCache {
  private readonly entries = new Map<string, { readonly etag: string; readonly data: unknown }>();

  constructor(private readonly limit: number) {}

  get(url: string): { readonly etag: string; readonly data: unknown } | undefined {
    const entry = this.entries.get(url);
    if (entry) {
      this.entries.delete(url);
      this.entries.set(url, entry);
    }
    return entry;
  }

  set(url: string, etag: string, data: unknown): void {
    this.entries.delete(url);
    this.entries.set(url, { etag, data });
    while (this.entries.size > this.limit) {
      const oldest = this.entries.keys().next();
      if (oldest.done) break;
      this.entries.delete(oldest.value);
    }
  }

  drop(url: string): void {
    this.entries.delete(url);
  }
}

export class Client {
  readonly base: string;
  private readonly fetcher: typeof fetch;
  private readonly retries: number;
  private readonly random: (bytes: Uint8Array<ArrayBuffer>) => Uint8Array<ArrayBuffer>;
  private readonly sleeper: (ms: number) => Promise<void>;
  private readonly cache: ValidatorCache;

  constructor(private readonly options: ClientOptions = {}) {
    this.base = (options.base ?? API_PREFIX).replace(/\/+$/, "");
    this.fetcher = options.fetch ?? ((input, init) => globalThis.fetch(input, init));
    this.retries = Math.max(0, Math.min(options.retries ?? DEFAULT_RETRIES, 6));
    this.random = options.random ?? defaultRandom;
    this.sleeper = options.sleep ?? defaultSleep;
    this.cache = new ValidatorCache(Math.max(1, options.cacheEntries ?? DEFAULT_CACHE_ENTRIES));
  }

  newIdempotencyKey(): string {
    return base64url(this.random(new Uint8Array(16)));
  }

  url(template: string, path?: Readonly<Record<string, string | number>>, query?: Readonly<Record<string, unknown>>): string {
    const expanded = expand(template, path);
    const rest = expanded.startsWith(API_PREFIX + "/") || expanded === API_PREFIX ? expanded.slice(API_PREFIX.length) : expanded;
    return this.base + rest + queryString(query);
  }

  call<I extends OperationId & keyof Schema>(id: I, init: Init<Schema[I]>): Promise<Result<Data<Schema[I]>>> {
    const meta: OperationMeta = operations[id];
    return this.request<Data<Schema[I]>>(meta, init);
  }

  get<P extends keyof paths>(path: P, init: Init<OperationAt<P, "get">>): Promise<Result<Data<OperationAt<P, "get">>>> {
    return this.at(path, "GET", init);
  }

  post<P extends keyof paths>(path: P, init: Init<OperationAt<P, "post">>): Promise<Result<Data<OperationAt<P, "post">>>> {
    return this.at(path, "POST", init);
  }

  put<P extends keyof paths>(path: P, init: Init<OperationAt<P, "put">>): Promise<Result<Data<OperationAt<P, "put">>>> {
    return this.at(path, "PUT", init);
  }

  patch<P extends keyof paths>(path: P, init: Init<OperationAt<P, "patch">>): Promise<Result<Data<OperationAt<P, "patch">>>> {
    return this.at(path, "PATCH", init);
  }

  delete<P extends keyof paths>(path: P, init: Init<OperationAt<P, "delete">>): Promise<Result<Data<OperationAt<P, "delete">>>> {
    return this.at(path, "DELETE", init);
  }

  private at<T>(path: string, method: HttpMethod, init: object): Promise<Result<T>> {
    const meta = byRoute.get(`${method} ${path}`);
    if (!meta) return Promise.reject(new ApiError(0, "unknown_operation", { reason: `${method} ${path}` }));
    return this.request<T>(meta, init);
  }

  private request<T>(meta: OperationMeta, init: object): Promise<Result<T>> {
    const parts = init as { path?: Record<string, string | number>; query?: Record<string, unknown>; body?: unknown } & CallOptions;
    return this.raw<T>(
      { method: meta.method as Uppercase<Method>, template: meta.path, path: parts.path, query: parts.query, body: parts.body, options: parts },
      meta,
    );
  }

  async raw<T>(req: RawRequest, meta?: Pick<OperationMeta, "idempotent" | "cache">): Promise<Result<T>> {
    const url = this.url(req.template, req.path, req.query);
    const idempotent = meta?.idempotent === true;
    const key = idempotent ? (req.options?.idempotencyKey ?? this.newIdempotencyKey()) : undefined;
    const cacheable = req.method === "GET" && meta?.cache === "etag";
    const retriable = req.method === "GET" || req.method === "HEAD" || idempotent;
    let steppedUp = false;
    for (let attempt = 0; ; attempt++) {
      const headers = this.headers(req, key, cacheable ? this.cache.get(url)?.etag : undefined);
      let response: Response;
      try {
        response = await this.fetcher(url, {
          method: req.method,
          headers,
          body: req.body === undefined ? null : JSON.stringify(req.body),
          credentials: "same-origin",
          cache: "no-store",
          redirect: "error",
          ...(req.options?.signal ? { signal: req.options.signal } : {}),
        });
      } catch (error) {
        if (req.options?.signal?.aborted) throw error;
        if (retriable && attempt < this.retries) {
          await this.sleeper(this.backoff(attempt));
          continue;
        }
        throw new ApiError(0, "network", { reason: error instanceof Error ? error.name : "fetch" });
      }
      const body = await this.body(response);
      if (response.status === 304 && cacheable) {
        const cached = this.cache.get(url);
        if (cached) return this.result<T>(response, cached.data as T, true);
        this.cache.drop(url);
        throw new ApiError(304, "stale_validator", { requestId: response.headers.get("X-Request-Id") });
      }
      if (response.ok) {
        const etag = response.headers.get("ETag");
        if (cacheable && etag) this.cache.set(url, etag, body);
        return this.result<T>(response, body as T, false);
      }
      const error = errorFrom(response.status, body, response.headers);
      const retryable =
        retriable && (response.status === 503 || (response.status === 409 && error.code === "idempotency_in_progress"));
      if (retryable && attempt < this.retries) {
        const wait = retryAfterMs(response.headers.get("Retry-After"));
        if (wait !== null && wait > MAX_RETRY_AFTER_MS) throw error;
        await this.sleeper(wait ?? this.backoff(attempt));
        continue;
      }
      if (response.status === 403 && error.code === "step_up_required" && !steppedUp && this.options.onStepUp) {
        const reason: StepUpReason = error.reason === "two_factor" ? "two_factor" : "reauth";
        steppedUp = true;
        if (await this.options.onStepUp(reason)) {
          attempt = -1;
          continue;
        }
      }
      throw error;
    }
  }

  private headers(req: RawRequest, key: string | undefined, etag: string | undefined): Headers {
    const headers = new Headers({ Accept: "application/json" });
    for (const [name, value] of Object.entries(req.options?.headers ?? {})) headers.set(name, value);
    if (req.body !== undefined) headers.set("Content-Type", "application/json");
    if (key !== undefined) headers.set("Idempotency-Key", key);
    if (etag !== undefined) headers.set("If-None-Match", etag);
    if (req.options?.ifMatch !== undefined) headers.set("If-Match", req.options.ifMatch);
    if (this.options.token !== undefined) headers.set("Authorization", "Bearer " + this.options.token);
    if (UNSAFE.has(req.method)) {
      const csrf = this.options.csrf?.();
      if (csrf) headers.set("X-CSRF-Token", csrf);
    } else {
      headers.delete("X-CSRF-Token");
    }
    return headers;
  }

  private async body(response: Response): Promise<unknown> {
    if (response.status === 204 || response.status === 304) return null;
    const type = response.headers.get("Content-Type") ?? "";
    const text = await response.text();
    if (text === "" || !/^application\/(?:[a-z0-9.+-]+\+)?json\b/i.test(type)) return null;
    try {
      return JSON.parse(text) as unknown;
    } catch {
      return null;
    }
  }

  private result<T>(response: Response, data: T, fromCache: boolean): Result<T> {
    return {
      data,
      status: fromCache ? 200 : response.status,
      headers: response.headers,
      etag: response.headers.get("ETag"),
      fromCache,
      replayed: response.headers.get("Idempotency-Replayed") === "true",
      requestId: response.headers.get("X-Request-Id"),
    };
  }

  private backoff(attempt: number): number {
    const jitter = (this.random(new Uint8Array(1))[0] ?? 0) / 255;
    return Math.min(MAX_RETRY_AFTER_MS, 250 * 2 ** attempt + Math.round(jitter * 250));
  }

  sleep(ms: number): Promise<void> {
    return this.sleeper(ms);
  }

  jitter(maxMs: number): number {
    const bytes = this.random(new Uint8Array(2));
    return Math.round((((bytes[0] ?? 0) << 8) | (bytes[1] ?? 0)) / 65535 * maxMs);
  }

  get transport(): typeof fetch {
    return this.fetcher;
  }

  get csrfToken(): string | null {
    return this.options.csrf?.() ?? null;
  }
}

export function createClient(options: ClientOptions = {}): Client {
  return new Client(options);
}
