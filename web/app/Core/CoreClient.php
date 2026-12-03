<?php

declare(strict_types=1);

namespace App\Core;

use App\Support\Clock;
use App\Support\Deadline;
use App\Support\Internal\CircuitBreaker;
use App\Support\Metrics;
use App\Support\PageId;
use App\Support\Phases;
use App\Support\RequestId;
use App\Support\Tracing\Spans;
use App\Support\Tracing\TraceContext;
use Closure;
use Fiber;
use GuzzleHttp\Exception\TransferException;
use Illuminate\Http\Client\ConnectionException;
use Illuminate\Http\Client\Factory as HttpFactory;
use Illuminate\Http\Client\PendingRequest;
use Illuminate\Http\Client\Pool;
use Illuminate\Http\Client\RequestException;
use Illuminate\Http\Client\Response;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\Sleep;
use InvalidArgumentException;
use JsonException;
use Psr\Http\Message\ResponseInterface;
use Throwable;

final class CoreClient
{
    public const PREFIX = '/internal/v1';

    public const MAX_RESPONSE_BYTES = 64 * 1024 * 1024;

    public const MAX_REQUEST_BYTES = 13 * 1024 * 1024;

    public const MAX_IMAGE_BYTES = 16 * 1024 * 1024;

    public const IMAGE_TYPES = ['image/jpeg', 'image/webp'];

    public const METHODS = ['GET', 'POST', 'PUT', 'PATCH', 'DELETE'];

    public const DOMAIN_UNAVAILABLE = ['photo_unavailable', 'photo_busy'];

    private const RETRYABLE = [502, 503, 504];

    private const GET_ATTEMPTS = 2;

    private const MAX_QUERY_BYTES = 2048;

    private const RETRY_PAUSE_MS = 100;

    private const TIMEOUT_SLACK_MS = 50;

    private const MAX_BATCH = 8;

    private bool $unresponsive = false;

    private bool $batching = false;

    public function __construct(
        private readonly HttpFactory $http,
        private readonly Signer $signer,
        private readonly RequestId $requestId,
        private readonly Metrics $metrics,
        private readonly CircuitBreaker $breaker,
        private readonly Deadline $deadline,
        private readonly TraceContext $trace,
        private readonly Spans $spans,
        private readonly string $baseUrl,
        private readonly float $connectTimeout = 2.0,
        private readonly float $timeout = 10.0,
        private readonly PageId $page = new PageId,
        private readonly Phases $phases = new Phases,
    ) {
        if (preg_match('#\Ahttp://(127\.[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}|\[::1\]|localhost):[0-9]{2,5}\z#', $baseUrl) !== 1) {
            throw new MisconfiguredService('DOXLAND_CORE_INTERNAL_URL');
        }
        if (! ($connectTimeout > 0.0 && $connectTimeout <= 10.0 && $timeout >= $connectTimeout && $timeout <= 30.0)) {
            throw new MisconfiguredService('doxland.core.timeout');
        }
    }

    /** @param array<string, string|int> $query */
    public function get(string $path, array $query, Actor $actor): CoreResponse
    {
        return $this->json('GET', $path, self::buildQuery($query), '', $actor, self::MAX_RESPONSE_BYTES);
    }

    /** @param array<string, string|int> $query */
    public function getWithin(string $path, array $query, Actor $actor, int $decodeLimit): CoreResponse
    {
        if ($decodeLimit < 1 || $decodeLimit > self::MAX_RESPONSE_BYTES) {
            throw new InvalidArgumentException('Invalid decode limit.');
        }

        return $this->json('GET', $path, self::buildQuery($query), '', $actor, $decodeLimit);
    }

    /** @param array<string, mixed> $body */
    public function post(string $path, array $body, Actor $actor): CoreResponse
    {
        return $this->write('POST', $path, $body, $actor);
    }

    /** @param array<string, mixed> $body */
    public function put(string $path, array $body, Actor $actor): CoreResponse
    {
        return $this->write('PUT', $path, $body, $actor);
    }

    /** @param array<string, mixed> $body */
    public function patch(string $path, array $body, Actor $actor): CoreResponse
    {
        return $this->write('PATCH', $path, $body, $actor);
    }

    public function delete(string $path, Actor $actor): CoreResponse
    {
        return $this->json('DELETE', $path, '', '', $actor, self::MAX_RESPONSE_BYTES);
    }

    /** @param array<string, mixed> $body */
    public function call(string $method, string $path, array $body, Actor $actor): CoreResponse
    {
        return match ($method) {
            'GET' => $this->get($path, [], $actor),
            'DELETE' => $this->delete($path, $actor),
            'POST', 'PUT', 'PATCH' => $this->write($method, $path, $body, $actor),
            default => throw new InvalidArgumentException('Unknown core method.'),
        };
    }

    public function image(string $path, Actor $actor): CoreImage
    {
        return $this->send('GET', $path, '', '', $actor, static fn (Response $response): CoreImage => self::toImage($response), true);
    }

    /** @param array<string, string> $headers */
    public function forward(string $method, string $path, string $rawQuery, string $body, Actor $actor, array $headers): CoreForward
    {
        if (preg_match('#\A/api(/[A-Za-z0-9._~%-]+)+\z#', $path) !== 1 || preg_match('#/\.{1,2}(/|\z)#', $path) === 1) {
            throw new InvalidArgumentException('Invalid gateway path.');
        }
        if (mb_strlen($body, '8bit') > self::MAX_REQUEST_BYTES || mb_strlen($rawQuery, '8bit') > self::MAX_QUERY_BYTES) {
            throw new InvalidArgumentException('Gateway request too large.');
        }

        return $this->send($method, $path, $rawQuery, $body, $actor, static fn (Response $response): CoreForward => self::toForward($response), false, $headers, true);
    }

    /** @param array<string, mixed> $body */
    private function write(string $method, string $path, array $body, Actor $actor): CoreResponse
    {
        if ($body !== [] && array_is_list($body)) {
            throw new InvalidArgumentException('A core request body must be a JSON object.');
        }
        $encoded = $body === [] ? '' : json_encode($body, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR);
        if (mb_strlen($encoded, '8bit') > self::MAX_REQUEST_BYTES) {
            return new CoreResponse(413, ['error' => ['code' => 'payload_too_large', 'message' => 'The request body is too large.']]);
        }

        return $this->json($method, $path, '', $encoded, $actor, self::MAX_RESPONSE_BYTES);
    }

    /** @param array<string, string|int> $query */
    public static function buildQuery(array $query): string
    {
        $parts = [];
        foreach ($query as $key => $value) {
            if (preg_match('/\A[a-z_]{1,32}\z/', $key) !== 1) {
                throw new InvalidArgumentException('Invalid query key.');
            }
            $value = (string) $value;
            if (! mb_check_encoding($value, 'UTF-8')) {
                throw new InvalidArgumentException('Query values must be valid UTF-8.');
            }
            $parts[] = $key.'='.rawurlencode($value);
        }
        $raw = implode('&', $parts);
        if (mb_strlen($raw, '8bit') > self::MAX_QUERY_BYTES) {
            throw new InvalidArgumentException('Query string too long.');
        }

        return $raw;
    }

    private function json(string $method, string $path, string $rawQuery, string $body, Actor $actor, int $decodeLimit): CoreResponse
    {
        return $this->send($method, $path, $rawQuery, $body, $actor, fn (Response $response): CoreResponse => $this->toCoreResponse($response, $decodeLimit), false);
    }

    /**
     * @template T of CoreResponse|CoreImage|CoreForward
     *
     * @param  Closure(Response): T  $parse
     * @param  array<string, string>  $extra
     * @return T
     */
    private function send(string $method, string $path, string $rawQuery, string $body, Actor $actor, Closure $parse, bool $binary, array $extra = [], bool $forwarded = false): CoreResponse|CoreImage|CoreForward
    {
        if (! in_array($method, self::METHODS, true)) {
            throw new InvalidArgumentException('Unknown core method.');
        }
        if ((! $forwarded && preg_match('#\A(/[A-Za-z0-9_-]+)+\z#', $path) !== 1) || mb_strlen($path, '8bit') > 1024) {
            throw new InvalidArgumentException('Invalid core path.');
        }
        $fullPath = self::PREFIX.$path;
        $url = $this->baseUrl.$fullPath.($rawQuery === '' ? '' : '?'.$rawQuery);
        $attempts = $method === 'GET' ? self::GET_ATTEMPTS : 1;
        $page = $actor->service === null ? $this->page->value() : null;

        for ($attempt = 1; ; $attempt++) {
            if ($this->unresponsive) {
                $this->refused('unresponsive', $method, $attempt);

                throw CoreUnavailable::transport();
            }
            $remaining = $this->deadline->remainingMs();
            if ($remaining < Deadline::MIN_CALL_MS) {
                $this->refused('deadline', $method, $attempt);

                throw CoreUnavailable::deadline();
            }
            $wait = $this->breaker->admit();
            if ($wait > 0) {
                $this->refused('breaker_open', $method, $attempt);

                throw CoreUnavailable::breakerOpen($wait);
            }

            $spanId = TraceContext::newSpanId();
            $headers = $this->signer->headers($method, $fullPath, $rawQuery, $body, $actor, null, null, $page) + $extra;
            $headers['X-Request-Id'] = $this->requestId->value();
            $headers['Accept'] = $binary ? implode(', ', self::IMAGE_TYPES) : 'application/json';
            $headers['traceparent'] = $this->trace->headerFor($spanId);
            $state = $this->trace->state();
            if ($state !== null) {
                $headers['tracestate'] = $state;
            }
            $headers[Deadline::HEADER] = $this->deadline->downstream();
            $seconds = $remaining / 1000;
            $limit = min($this->timeout, $seconds);
            $started = Clock::now();

            try {
                $response = $this->transport($method, $url, $headers, $body, $limit, min($this->connectTimeout, $seconds), $binary ? self::MAX_IMAGE_BYTES : self::MAX_RESPONSE_BYTES);
            } catch (ConnectionException|RequestException|TransferException) {
                $this->breaker->record(false);
                $this->span($spanId, $method, $started, null, 'transport');
                $this->timed($method, $started);
                $timedOut = (Clock::now() - $started) * 1000 >= $limit * 1000 - self::TIMEOUT_SLACK_MS;
                if ($timedOut) {
                    $this->unresponsive = true;
                } elseif ($attempt < $attempts && $this->deadline->remainingMs() >= Deadline::RETRY_MIN_MS + self::RETRY_PAUSE_MS) {
                    Sleep::for(self::pause($attempt))->milliseconds();

                    continue;
                }
                $this->metrics->increment('doxland_web_core_calls_total', ['status_class' => 'error']);
                Log::warning('core unavailable', ['kind' => $timedOut ? 'timeout' : 'transport', 'method' => $method, 'attempt' => $attempt]);

                throw CoreUnavailable::transport();
            }
            $this->timed($method, $started);

            $status = $response->status();
            if ($status === 409 && $page !== null && $this->page->prefetch() && self::errorCodeOf($response) === PrefetchRefused::CODE) {
                $this->breaker->record(true);
                $this->span($spanId, $method, $started, $status, null);
                $this->metrics->increment('doxland_web_core_calls_total', ['status_class' => '4xx']);

                throw new PrefetchRefused;
            }
            if ($status === 503 && ! $binary && in_array(self::errorCodeOf($response), self::DOMAIN_UNAVAILABLE, true)) {
                $this->breaker->record(true);
                $this->span($spanId, $method, $started, $status, null);
                $this->metrics->increment('doxland_web_core_calls_total', ['status_class' => '5xx']);

                return $parse($response);
            }
            $failed = $status >= 500 || $status === 401 || $status < 200 || ($status >= 300 && $status < 400 && ! ($status === 304 && $forwarded));
            if ($failed) {
                $this->breaker->record(false);
                $this->span($spanId, $method, $started, $status, $status === 401 ? 'unauthorized' : 'status');
                $toldToWait = $status === 503 && $response->header('Retry-After') !== '';
                if ($attempt < $attempts && in_array($status, self::RETRYABLE, true) && ! $toldToWait
                    && $this->deadline->remainingMs() >= Deadline::RETRY_MIN_MS + self::RETRY_PAUSE_MS) {
                    Sleep::for(self::pause($attempt))->milliseconds();

                    continue;
                }
                $this->metrics->increment('doxland_web_core_calls_total', ['status_class' => $status < 200 || $status >= 600 ? 'error' : intdiv($status, 100).'xx']);
                Log::warning('core unavailable', [
                    'kind' => $status === 401 ? 'unauthorized' : 'status',
                    'core_status' => $status,
                    'method' => $method,
                    'attempt' => $attempt,
                ]);

                throw CoreUnavailable::status($status);
            }

            try {
                $parsed = $parse($response);
            } catch (CoreUnavailable $malformed) {
                $this->breaker->record(false);
                $this->span($spanId, $method, $started, $status, $malformed->reason);
                $this->metrics->increment('doxland_web_core_calls_total', ['status_class' => 'error']);
                Log::warning('core unavailable', ['kind' => $malformed->reason, 'core_status' => $status, 'method' => $method, 'attempt' => $attempt]);

                throw $malformed;
            }
            $this->breaker->record(true);
            $this->span($spanId, $method, $started, $status, null);
            $this->metrics->increment('doxland_web_core_calls_total', ['status_class' => intdiv($status, 100).'xx']);

            return $parsed;
        }
    }

    private static function errorCodeOf(Response $response): ?string
    {
        $raw = $response->body();
        if ($raw === '' || mb_strlen($raw, '8bit') > 4096) {
            return null;
        }
        try {
            $decoded = json_decode($raw, true, 8, JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            return null;
        }
        $code = is_array($decoded) && is_array($decoded['error'] ?? null) ? ($decoded['error']['code'] ?? null) : null;

        return is_string($code) ? $code : null;
    }

    public static function pause(int $attempt): int
    {
        $base = self::RETRY_PAUSE_MS * (2 ** max(0, min(4, $attempt - 1)));

        return intdiv($base, 2) + random_int(0, intdiv($base, 2));
    }

    /**
     * @param  array<string, Closure(): mixed>  $tasks
     * @return array<string, mixed>
     */
    public function concurrently(array $tasks): array
    {
        $results = $this->run($tasks);
        foreach ($results as $result) {
            if ($result instanceof Throwable) {
                throw $result;
            }
        }

        return $results;
    }

    /**
     * @param  array<string, Closure(): mixed>  $tasks
     * @return array<string, mixed>
     */
    private function run(array $tasks): array
    {
        if ($this->batching || count($tasks) < 2 || count($tasks) > self::MAX_BATCH) {
            $out = [];
            foreach ($tasks as $key => $task) {
                try {
                    $out[$key] = $task();
                } catch (Throwable $exception) {
                    $out[$key] = $exception;
                }
            }

            return $out;
        }
        $this->batching = true;
        $started = Clock::now();
        $results = [];
        $pending = [];
        $fibers = [];
        try {
            foreach ($tasks as $key => $task) {
                $fibers[$key] = new Fiber($task);
                $this->advance($key, $fibers[$key], null, $results, $pending);
            }
            while ($pending !== []) {
                $round = $pending;
                $pending = [];
                $answers = $this->http->pool(static function (Pool $pool) use ($round): array {
                    $sent = [];
                    foreach ($round as $key => $spec) {
                        $sent[] = self::configure($pool->as($key), self::headersOf($spec['headers'] ?? null), self::floatOf($spec['timeout'] ?? null), self::floatOf($spec['connect'] ?? null), is_int($spec['max'] ?? null) ? $spec['max'] : self::MAX_RESPONSE_BYTES, is_string($spec['body'] ?? null) ? $spec['body'] : '')
                            ->send(is_string($spec['method'] ?? null) ? $spec['method'] : 'GET', is_string($spec['url'] ?? null) ? $spec['url'] : '');
                    }

                    return $sent;
                });
                $this->metrics->increment('doxland_web_core_batches_total', ['calls' => (string) min(self::MAX_BATCH, count($round))]);
                foreach (array_keys($round) as $key) {
                    $answer = $answers[$key] ?? null;
                    $this->advance($key, $fibers[$key], $answer instanceof Response || $answer instanceof Throwable ? $answer : new ConnectionException('The batched core call has no answer.'), $results, $pending);
                }
            }
        } finally {
            $this->batching = false;
            $this->phases->add('core', Clock::now() - $started);
        }

        return $results;
    }

    /**
     * @param  Fiber<mixed, mixed, mixed, mixed>  $fiber
     * @param  array<string, mixed>  $results
     * @param  array<string, array<string, mixed>>  $pending
     */
    private function advance(string $key, Fiber $fiber, Response|Throwable|null $answer, array &$results, array &$pending): void
    {
        try {
            $request = $fiber->isStarted() ? $fiber->resume($answer) : $fiber->start();
        } catch (Throwable $exception) {
            $results[$key] = $exception;

            return;
        }
        if ($fiber->isTerminated()) {
            $results[$key] = $fiber->getReturn();

            return;
        }
        if (! is_array($request) || ! is_string($request['method'] ?? null) || ! is_string($request['url'] ?? null)) {
            throw new InvalidArgumentException('A batched task suspended outside a core call.');
        }
        $spec = [];
        foreach ($request as $name => $value) {
            if (is_string($name)) {
                $spec[$name] = $value;
            }
        }
        $pending[$key] = $spec;
    }

    /** @return array<string, string> */
    private static function headersOf(mixed $value): array
    {
        $out = [];
        foreach (is_array($value) ? $value : [] as $name => $header) {
            if (is_string($name) && is_string($header)) {
                $out[$name] = $header;
            }
        }

        return $out;
    }

    private static function floatOf(mixed $value): float
    {
        return is_float($value) || is_int($value) ? (float) $value : 1.0;
    }

    /** @param array<string, string> $headers */
    private static function configure(PendingRequest $request, array $headers, float $timeout, float $connectTimeout, int $maxBytes, string $body): PendingRequest
    {
        $request = $request
            ->withHeaders($headers)
            ->connectTimeout($connectTimeout)
            ->timeout($timeout)
            ->withoutRedirecting()
            ->withOptions([
                'proxy' => ['no' => ['*']],
                'decode_content' => false,
                'http_errors' => false,
                'on_headers' => static function (ResponseInterface $response) use ($maxBytes): void {
                    $length = $response->getHeaderLine('Content-Length');
                    if ($length !== '' && (! ctype_digit($length) || mb_strlen($length, '8bit') > 12 || (int) $length > $maxBytes)) {
                        throw CoreUnavailable::oversized();
                    }
                },
            ]);
        if ($body !== '') {
            $request = $request->withBody($body, 'application/json');
        }

        return $request;
    }

    /** @param array<string, string> $headers */
    private function transport(string $method, string $url, array $headers, string $body, float $timeout, float $connectTimeout, int $maxBytes): Response
    {
        if ($this->batching && Fiber::getCurrent() !== null) {
            $answer = Fiber::suspend(['method' => $method, 'url' => $url, 'headers' => $headers, 'body' => $body, 'timeout' => $timeout, 'connect' => $connectTimeout, 'max' => $maxBytes]);
            if ($answer instanceof Throwable) {
                throw $answer;
            }
            if (! $answer instanceof Response) {
                throw new ConnectionException('The batched core call has no answer.');
            }

            return $answer;
        }

        return self::configure($this->http->withHeaders([]), $headers, $timeout, $connectTimeout, $maxBytes, $body)->send($method, $url);
    }

    private static function toForward(Response $response): CoreForward
    {
        $raw = $response->body();
        if (mb_strlen($raw, '8bit') > self::MAX_RESPONSE_BYTES) {
            throw CoreUnavailable::oversized();
        }
        $headers = [];
        foreach (CoreForward::PASSED_HEADERS as $name) {
            $value = $response->header($name);
            if ($value !== '' && mb_strlen($value, '8bit') <= 1024 && preg_match('/[\x00-\x1F\x7F]/', $value) !== 1) {
                $headers[$name] = $value;
            }
        }
        $type = mb_strtolower(trim(explode(';', $headers['Content-Type'] ?? '', 2)[0]));
        if ($raw !== '' && $type !== 'application/json') {
            throw CoreUnavailable::malformed('content_type');
        }

        return new CoreForward($response->status(), $headers, $raw);
    }

    private function toCoreResponse(Response $response, int $decodeLimit): CoreResponse
    {
        $status = $response->status();
        $raw = $response->body();
        $size = mb_strlen($raw, '8bit');
        if ($size > self::MAX_RESPONSE_BYTES) {
            throw CoreUnavailable::oversized();
        }
        $retryAfter = self::retryAfterHeader($response->header('Retry-After'));
        $success = $status >= 200 && $status < 300;

        if ($status === 204 || $raw === '') {
            if ($success && $status !== 204) {
                throw CoreUnavailable::malformed('body');
            }

            return new CoreResponse($status, [], $retryAfter);
        }

        if ($success && $size > $decodeLimit) {
            return new CoreResponse($status, [], $retryAfter, true);
        }

        $type = mb_strtolower(trim(explode(';', $response->header('Content-Type'), 2)[0]));
        try {
            $decoded = $type === 'application/json' ? json_decode($raw, true, 64, JSON_THROW_ON_ERROR) : null;
        } catch (JsonException) {
            $decoded = null;
        }

        if (! is_array($decoded) || ($decoded !== [] && array_is_list($decoded)) || ($decoded === [] && trim($raw) !== '{}')) {
            if ($success) {
                throw CoreUnavailable::malformed('json');
            }

            return new CoreResponse($status, [], $retryAfter);
        }

        $json = [];
        foreach ($decoded as $key => $value) {
            if (is_string($key)) {
                $json[$key] = $value;
            }
        }

        return new CoreResponse($status, $json, $retryAfter);
    }

    private static function toImage(Response $response): CoreImage
    {
        $status = $response->status();
        if ($status !== 200) {
            return new CoreImage($status, null, '');
        }
        $raw = $response->body();
        $type = match (mb_strtolower(trim(explode(';', $response->header('Content-Type'), 2)[0]))) {
            'image/jpeg' => 'image/jpeg',
            'image/webp' => 'image/webp',
            default => throw CoreUnavailable::malformed('content_type'),
        };
        $signed = $type === 'image/jpeg'
            ? str_starts_with($raw, "\xFF\xD8\xFF")
            : str_starts_with($raw, 'RIFF') && mb_substr($raw, 8, 4, '8bit') === 'WEBP';
        if (! $signed || mb_strlen($raw, '8bit') > self::MAX_IMAGE_BYTES) {
            throw CoreUnavailable::malformed('image');
        }

        return new CoreImage(200, $type, $raw);
    }

    private function timed(string $method, float $started): void
    {
        $elapsed = Clock::now() - $started;
        if (! $this->batching) {
            $this->phases->add('core', $elapsed);
        }
        $this->metrics->observe('doxland_web_core_call_seconds', ['method' => mb_strtolower($method)], $elapsed);
    }

    private function refused(string $reason, string $method, int $attempt): void
    {
        $this->metrics->increment('doxland_web_core_refusals_total', ['reason' => $reason]);
        Log::warning('core call refused', ['kind' => $reason, 'method' => $method, 'attempt' => $attempt]);
    }

    private function span(string $spanId, string $method, float $started, ?int $status, ?string $error): void
    {
        if (! $this->spans->enabled()) {
            return;
        }
        $attributes = ['http.request.method' => $method];
        if ($status !== null) {
            $attributes['http.response.status_code'] = $status;
        }
        if ($error !== null) {
            $attributes['error.type'] = $error;
        }
        $this->spans->record($spanId, $this->trace->spanId(), $method.' core', Spans::CLIENT, $started, Clock::now(), $attributes, $error !== null);
    }

    private static function retryAfterHeader(string $value): ?int
    {
        if ($value === '' || ! ctype_digit($value) || mb_strlen($value, '8bit') > 6) {
            return null;
        }

        return min((int) $value, 86400);
    }
}
