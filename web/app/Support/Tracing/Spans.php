<?php

declare(strict_types=1);

namespace App\Support\Tracing;

final class Spans
{
    public const SERVER = 2;

    public const CLIENT = 3;

    public const MAX_PER_REQUEST = 64;

    public const ATTRIBUTES = [
        'http.request.method', 'http.route', 'http.response.status_code', 'doxland.listener',
        'doxland.actor', 'doxland.job', 'error.type',
    ];

    /** @var list<array{trace_id: string, span_id: string, parent_span_id: string|null, name: string, kind: int, start: float, end: float, attributes: array<string, string|int>, error: bool}> */
    private array $spans = [];

    private int $dropped = 0;

    public function __construct(
        private readonly TraceContext $trace,
        private readonly bool $exporting,
    ) {}

    public function enabled(): bool
    {
        return $this->exporting && $this->trace->sampled();
    }

    /** @param array<string, string|int> $attributes */
    public function record(string $spanId, ?string $parentSpanId, string $name, int $kind, float $start, float $end, array $attributes, bool $error): void
    {
        if (! $this->enabled()) {
            return;
        }
        if (count($this->spans) >= self::MAX_PER_REQUEST) {
            $this->dropped++;

            return;
        }
        $kept = [];
        foreach ($attributes as $key => $value) {
            if (in_array($key, self::ATTRIBUTES, true) && (is_int($value) || preg_match('/\A[A-Za-z0-9_.\/{}:-]{1,128}\z/', $value) === 1)) {
                $kept[$key] = $value;
            }
        }
        $this->spans[] = [
            'trace_id' => $this->trace->traceId(),
            'span_id' => $spanId,
            'parent_span_id' => $parentSpanId,
            'name' => preg_match('/\A[A-Za-z0-9_.\/{} -]{1,96}\z/', $name) === 1 ? $name : 'span',
            'kind' => $kind === self::CLIENT ? self::CLIENT : self::SERVER,
            'start' => $start,
            'end' => max($start, $end),
            'attributes' => $kept,
            'error' => $error,
        ];
    }

    /** @return list<array{trace_id: string, span_id: string, parent_span_id: string|null, name: string, kind: int, start: float, end: float, attributes: array<string, string|int>, error: bool}> */
    public function drain(): array
    {
        $spans = $this->spans;
        $this->spans = [];

        return $spans;
    }

    public function dropped(): int
    {
        $dropped = $this->dropped;
        $this->dropped = 0;

        return $dropped;
    }
}
