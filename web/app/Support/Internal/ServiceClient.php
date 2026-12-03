<?php

declare(strict_types=1);

namespace App\Support\Internal;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreResponse;
use App\Core\MisconfiguredService;
use App\Core\Signer;
use App\Pay\PayUnavailable;
use App\Support\Clock;
use App\Support\Deadline;
use App\Support\Metrics;
use App\Support\RequestId;
use App\Support\Tracing\Spans;
use App\Support\Tracing\TraceContext;
use App\Telegram\TgUnavailable;
use GuzzleHttp\Exception\TransferException;
use Illuminate\Http\Client\ConnectionException;
use Illuminate\Http\Client\Factory as HttpFactory;
use Illuminate\Http\Client\RequestException;
use Illuminate\Http\Client\Response;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\Sleep;
use InvalidArgumentException;
use JsonException;
use Psr\Http\Message\ResponseInterface;

final class ServiceClient
{
    public const PREFIX = '/internal/v1';

    public const MAX_RESPONSE_BYTES = 2 * 1024 * 1024;

    public const MAX_REQUEST_BYTES = 64 * 1024;

    public const SERVICES = [
        'pay' => ['algorithm' => Signer::PAY_ALGORITHM, 'url' => 'DOXLAND_PAY_INTERNAL_URL'],
        'tg' => ['algorithm' => Signer::TG_ALGORITHM, 'url' => 'DOXLAND_TG_INTERNAL_URL'],
    ];

    public const DOMAIN_UNAVAILABLE = ['payments_paused', 'price_unavailable'];

    private const RETRYABLE = [502, 503, 504];

    private const GET_ATTEMPTS = 2;

    private const RETRY_PAUSE_MS = 100;

    private const TIMEOUT_SLACK_MS = 50;

    private const LOOPBACK_URL = '#\Ahttp://(127\.[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}|\[::1\]|localhost):[0-9]{2,5}\z#';

    public readonly string $service;

    private bool $unresponsive = false;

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
        private readonly float $timeout = 5.0,
    ) {
        $this->service = $breaker->service;
        $profile = self::SERVICES[$this->service] ?? throw new InvalidArgumentException('A service client serves pay or tg.');
        if ($signer->algorithm() !== $profile['algorithm']) {
            throw new InvalidArgumentException('The signer belongs to another service.');
        }
        if (preg_match(self::LOOPBACK_URL, $baseUrl) !== 1) {
            throw new MisconfiguredService($profile['url']);
        }
        if (! ($connectTimeout > 0.0 && $connectTimeout <= 10.0 && $timeout >= $connectTimeout && $timeout <= 30.0)) {
            throw new MisconfiguredService('doxland.'.$this->service.'.timeout');
        }
    }

    /** @param array<string, string|int> $query */
    public function get(string $path, array $query, Actor $actor): CoreResponse
    {
        return $this->send('GET', $path, CoreClient::buildQuery($query), '', $actor);
    }

    /** @param array<string, mixed> $body */
    public function post(string $path, array $body, Actor $actor): CoreResponse
    {
        if ($body !== [] && array_is_list($body)) {
            throw new InvalidArgumentException('A service request body must be a JSON object.');
        }
        $encoded = $body === [] ? '{}' : json_encode($body, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR);
        if (mb_strlen($encoded, '8bit') > self::MAX_REQUEST_BYTES) {
            throw new InvalidArgumentException('A service request body is limited to 64 KiB.');
        }

        return $this->send('POST', $path, '', $encoded, $actor);
    }

    private function send(string $method, string $path, string $rawQuery, string $body, Actor $actor): CoreResponse
    {
        if (preg_match('#\A(/[A-Za-z0-9_-]+)+\z#', $path) !== 1 || mb_strlen($path, '8bit') > 512) {
            throw new InvalidArgumentException('Invalid service path.');
        }
        $actor = $actor->withoutAddress();
        $fullPath = self::PREFIX.$path;
        $url = $this->baseUrl.$fullPath.($rawQuery === '' ? '' : '?'.$rawQuery);
        $attempts = $method === 'GET' ? self::GET_ATTEMPTS : 1;
        $class = $this->service === 'pay' ? PayUnavailable::class : TgUnavailable::class;

        for ($attempt = 1; ; $attempt++) {
            if ($this->unresponsive) {
                $this->refused('unresponsive', $method, $attempt);

                throw $class::transport();
            }
            $remaining = $this->deadline->remainingMs();
            if ($remaining < Deadline::MIN_CALL_MS) {
                $this->refused('deadline', $method, $attempt);

                throw $class::deadline();
            }
            $wait = $this->breaker->admit();
            if ($wait > 0) {
                $this->refused('breaker_open', $method, $attempt);

                throw $class::breakerOpen($wait);
            }

            $spanId = TraceContext::newSpanId();
            $headers = $this->signer->headers($method, $fullPath, $rawQuery, $body, $actor);
            $headers['X-Request-Id'] = $this->requestId->value();
            $headers['Accept'] = 'application/json';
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
                $response = $this->transport($method, $url, $headers, $body, $limit, min($this->connectTimeout, $seconds));
            } catch (ConnectionException|RequestException|TransferException) {
                $this->breaker->record(false);
                $this->span($spanId, $method, $started, null, 'transport');
                $timedOut = (Clock::now() - $started) * 1000 >= $limit * 1000 - self::TIMEOUT_SLACK_MS;
                if ($timedOut) {
                    $this->unresponsive = true;
                } elseif ($attempt < $attempts && $this->deadline->remainingMs() >= Deadline::RETRY_MIN_MS + self::RETRY_PAUSE_MS) {
                    Sleep::for(self::RETRY_PAUSE_MS)->milliseconds();

                    continue;
                }
                $this->counted('error');
                Log::warning($this->service.' unavailable', ['kind' => $timedOut ? 'timeout' : 'transport', 'method' => $method, 'attempt' => $attempt]);

                throw $class::transport();
            }

            $status = $response->status();
            if ($status === 503) {
                $answer = $this->decoded($response, true);
                if ($answer !== null && in_array($answer->errorCode(), self::DOMAIN_UNAVAILABLE, true)) {
                    $this->breaker->record(true);
                    $this->span($spanId, $method, $started, $status, null);
                    $this->counted('5xx');

                    return $answer;
                }
            }
            $failed = $status >= 500 || $status === 401 || $status < 200 || ($status >= 300 && $status < 400);
            if ($failed) {
                $this->breaker->record(false);
                $this->span($spanId, $method, $started, $status, $status === 401 ? 'unauthorized' : 'status');
                $toldToWait = $status === 503 && $response->header('Retry-After') !== '';
                if ($attempt < $attempts && in_array($status, self::RETRYABLE, true) && ! $toldToWait
                    && $this->deadline->remainingMs() >= Deadline::RETRY_MIN_MS + self::RETRY_PAUSE_MS) {
                    Sleep::for(self::RETRY_PAUSE_MS)->milliseconds();

                    continue;
                }
                $this->counted($status < 200 || $status >= 600 ? 'error' : intdiv($status, 100).'xx');
                Log::warning($this->service.' unavailable', [
                    'kind' => $status === 401 ? 'unauthorized' : 'status',
                    'service_status' => $status,
                    'method' => $method,
                    'attempt' => $attempt,
                ]);

                throw $class::status($status);
            }

            try {
                $parsed = $this->decoded($response, false) ?? throw $class::malformed('json');
            } catch (ServiceUnavailable $malformed) {
                $this->breaker->record(false);
                $this->span($spanId, $method, $started, $status, $malformed->reason);
                $this->counted('error');
                Log::warning($this->service.' unavailable', ['kind' => $malformed->reason, 'service_status' => $status, 'method' => $method, 'attempt' => $attempt]);

                throw $malformed;
            }
            $this->breaker->record(true);
            $this->span($spanId, $method, $started, $status, null);
            $this->counted(intdiv($status, 100).'xx');

            return $parsed;
        }
    }

    /** @param array<string, string> $headers */
    private function transport(string $method, string $url, array $headers, string $body, float $timeout, float $connectTimeout): Response
    {
        $class = $this->service === 'pay' ? PayUnavailable::class : TgUnavailable::class;
        $request = $this->http
            ->withHeaders($headers)
            ->connectTimeout($connectTimeout)
            ->timeout($timeout)
            ->withoutRedirecting()
            ->withOptions([
                'proxy' => ['no' => ['*']],
                'decode_content' => false,
                'http_errors' => false,
                'on_headers' => static function (ResponseInterface $response) use ($class): void {
                    $length = $response->getHeaderLine('Content-Length');
                    if ($length !== '' && (! ctype_digit($length) || mb_strlen($length, '8bit') > 12 || (int) $length > self::MAX_RESPONSE_BYTES)) {
                        throw $class::oversized();
                    }
                },
            ]);
        if ($method === 'POST') {
            $request = $request->withBody($body, 'application/json');
        }

        return $request->send($method, $url);
    }

    private function decoded(Response $response, bool $errorOnly): ?CoreResponse
    {
        $class = $this->service === 'pay' ? PayUnavailable::class : TgUnavailable::class;
        $status = $response->status();
        $raw = $response->body();
        if (mb_strlen($raw, '8bit') > self::MAX_RESPONSE_BYTES) {
            throw $class::oversized();
        }
        $retryAfter = self::retryAfterHeader($response->header('Retry-After'));
        $success = $status >= 200 && $status < 300;
        if ($status === 204) {
            if ($raw !== '') {
                throw $class::malformed('body');
            }

            return new CoreResponse(204, [], $retryAfter);
        }
        if ($raw === '') {
            if ($success) {
                throw $class::malformed('body');
            }

            return new CoreResponse($status, [], $retryAfter);
        }
        $type = mb_strtolower(trim(explode(';', $response->header('Content-Type'), 2)[0]));
        try {
            $decoded = $type === 'application/json' ? json_decode($raw, true, 64, JSON_THROW_ON_ERROR) : null;
        } catch (JsonException) {
            $decoded = null;
        }
        if (! is_array($decoded) || ($decoded !== [] && array_is_list($decoded))) {
            if ($success && ! $errorOnly) {
                throw $class::malformed('json');
            }

            return $errorOnly ? null : new CoreResponse($status, [], $retryAfter);
        }
        $json = [];
        foreach ($decoded as $key => $value) {
            if (is_string($key)) {
                $json[$key] = $value;
            }
        }

        return new CoreResponse($status, $json, $retryAfter);
    }

    private function counted(string $statusClass): void
    {
        $this->metrics->increment('doxland_web_'.$this->service.'_calls_total', ['status_class' => $statusClass]);
    }

    private function refused(string $reason, string $method, int $attempt): void
    {
        Log::warning($this->service.' call refused', ['kind' => $reason, 'method' => $method, 'attempt' => $attempt]);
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
        $this->spans->record($spanId, $this->trace->spanId(), $method.' '.$this->service, Spans::CLIENT, $started, Clock::now(), $attributes, $error !== null);
    }

    private static function retryAfterHeader(string $value): ?int
    {
        if ($value === '' || ! ctype_digit($value) || mb_strlen($value, '8bit') > 6) {
            return null;
        }

        return min((int) $value, 86400);
    }
}
