<?php

declare(strict_types=1);

namespace App\Support\Tracing;

use App\Core\MisconfiguredService;
use App\Support\Metrics;
use Illuminate\Http\Client\Factory as HttpFactory;
use Throwable;

final readonly class OtlpExporter
{
    public const SERVICE = 'doxland-web';

    public const TIMEOUT = 10.0;

    public const CONNECT_TIMEOUT = 2.0;

    public function __construct(
        private HttpFactory $http,
        private ?string $endpoint,
        private Metrics $metrics,
    ) {}

    public static function endpoint(mixed $value): ?string
    {
        if ($value === null || $value === '') {
            return null;
        }
        if (! is_string($value) || mb_strlen($value, '8bit') > 512 || preg_match('/[\x00-\x20\x7F]/', $value) === 1) {
            throw new MisconfiguredService('DOXLAND_OTLP_ENDPOINT');
        }
        $parts = parse_url($value);
        $scheme = is_array($parts) ? ($parts['scheme'] ?? null) : null;
        $host = is_array($parts) ? ($parts['host'] ?? null) : null;
        if (! is_array($parts) || ! is_string($scheme) || ! is_string($host) || $host === ''
            || isset($parts['user']) || isset($parts['pass']) || isset($parts['query']) || isset($parts['fragment'])) {
            throw new MisconfiguredService('DOXLAND_OTLP_ENDPOINT');
        }
        $scheme = mb_strtolower($scheme);
        $loopback = preg_match('/\A127\.[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}\z/', $host) === 1 || $host === '[::1]';
        if ($scheme !== 'https' && ! ($scheme === 'http' && $loopback)) {
            throw new MisconfiguredService('DOXLAND_OTLP_ENDPOINT');
        }

        return rtrim($value, '/');
    }

    public function enabled(): bool
    {
        return $this->endpoint !== null;
    }

    /** @param list<array{trace_id: string, span_id: string, parent_span_id: string|null, name: string, kind: int, start: float, end: float, attributes: array<string, string|int>, error: bool}> $spans */
    public function export(array $spans): bool
    {
        if ($this->endpoint === null || $spans === []) {
            return $spans === [];
        }
        try {
            $response = $this->http
                ->connectTimeout(self::CONNECT_TIMEOUT)
                ->timeout(self::TIMEOUT)
                ->withoutRedirecting()
                ->withOptions(['proxy' => ['no' => ['*']], 'http_errors' => false])
                ->withBody(json_encode(self::payload($spans), JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR), 'application/json')
                ->post($this->endpoint.'/v1/traces');
        } catch (Throwable $exception) {
            $this->metrics->degraded('otlp', 'export', $exception);

            return false;
        }

        return $response->successful();
    }

    /**
     * @param  list<array{trace_id: string, span_id: string, parent_span_id: string|null, name: string, kind: int, start: float, end: float, attributes: array<string, string|int>, error: bool}>  $spans
     * @return array<string, mixed>
     */
    public static function payload(array $spans): array
    {
        $encoded = [];
        foreach ($spans as $span) {
            $attributes = [];
            foreach ($span['attributes'] as $key => $value) {
                $attributes[] = ['key' => $key, 'value' => is_int($value) ? ['intValue' => (string) $value] : ['stringValue' => $value]];
            }
            $item = [
                'traceId' => $span['trace_id'],
                'spanId' => $span['span_id'],
                'name' => $span['name'],
                'kind' => $span['kind'],
                'startTimeUnixNano' => self::nanos($span['start']),
                'endTimeUnixNano' => self::nanos($span['end']),
                'attributes' => $attributes,
                'status' => ['code' => $span['error'] ? 2 : 0],
            ];
            if ($span['parent_span_id'] !== null) {
                $item['parentSpanId'] = $span['parent_span_id'];
            }
            $encoded[] = $item;
        }

        return ['resourceSpans' => [[
            'resource' => ['attributes' => [['key' => 'service.name', 'value' => ['stringValue' => self::SERVICE]]]],
            'scopeSpans' => [['scope' => ['name' => self::SERVICE], 'spans' => $encoded]],
        ]]];
    }

    private static function nanos(float $seconds): string
    {
        $micros = (int) round($seconds * 1_000_000);

        return $micros <= 0 ? '0' : $micros.'000';
    }
}
