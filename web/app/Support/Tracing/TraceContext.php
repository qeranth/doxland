<?php

declare(strict_types=1);

namespace App\Support\Tracing;

use App\Core\MisconfiguredService;

final class TraceContext
{
    public const TRACEPARENT = '/\A00-([0-9a-f]{32})-([0-9a-f]{16})-([0-9a-f]{2})\z/';

    public const MAX_TRACESTATE_BYTES = 512;

    public const MAX_TRACESTATE_MEMBERS = 32;

    private const ZERO_TRACE = '00000000000000000000000000000000';

    private const ZERO_SPAN = '0000000000000000';

    private const KEY = '/\A(?:[a-z][a-z0-9_*\/-]{0,255}|[a-z0-9][a-z0-9_*\/-]{0,240}@[a-z][a-z0-9_*\/-]{0,13})\z/';

    private const VALUE = '/\A[\x20-\x2B\x2D-\x3C\x3E-\x7E]{0,255}[\x21-\x2B\x2D-\x3C\x3E-\x7E]\z/';

    private string $traceId;

    private string $spanId;

    private ?string $parentSpanId = null;

    private bool $sampled = false;

    private ?string $tracestate = null;

    public function __construct()
    {
        $this->traceId = self::newTraceId();
        $this->spanId = self::newSpanId();
    }

    /** @return array{trace_id: string, span_id: string, sampled: bool}|null */
    public static function parse(?string $header): ?array
    {
        if ($header === null || preg_match(self::TRACEPARENT, $header, $match) !== 1) {
            return null;
        }
        if ($match[1] === self::ZERO_TRACE || $match[2] === self::ZERO_SPAN) {
            return null;
        }

        return ['trace_id' => $match[1], 'span_id' => $match[2], 'sampled' => (hexdec($match[3]) & 1) === 1];
    }

    public static function tracestate(?string $header): ?string
    {
        if ($header === null || $header === '' || mb_strlen($header, '8bit') > self::MAX_TRACESTATE_BYTES) {
            return null;
        }
        $members = [];
        $keys = [];
        foreach (explode(',', $header) as $part) {
            $member = trim($part, " \t");
            if ($member === '') {
                continue;
            }
            $separator = mb_strpos($member, '=', 0, '8bit');
            if ($separator === false) {
                return null;
            }
            $key = mb_substr($member, 0, $separator, '8bit');
            $value = mb_substr($member, $separator + 1, null, '8bit');
            if (preg_match(self::KEY, $key) !== 1 || preg_match(self::VALUE, $value) !== 1 || isset($keys[$key])) {
                return null;
            }
            $keys[$key] = true;
            $members[] = $key.'='.$value;
            if (count($members) > self::MAX_TRACESTATE_MEMBERS) {
                return null;
            }
        }

        return $members === [] ? null : implode(',', $members);
    }

    public static function ratio(mixed $value): float
    {
        if ($value === null || $value === '') {
            return 0.0;
        }
        if (is_string($value) && preg_match('/\A(?:0|1|0?\.[0-9]{1,6}|1\.0{1,6})\z/', $value) === 1) {
            return (float) $value;
        }
        if ((is_float($value) || is_int($value)) && $value >= 0 && $value <= 1) {
            return (float) $value;
        }

        throw new MisconfiguredService('DOXLAND_TRACE_SAMPLE_RATIO');
    }

    public static function newTraceId(): string
    {
        do {
            $id = bin2hex(random_bytes(16));
        } while ($id === self::ZERO_TRACE);

        return $id;
    }

    public static function newSpanId(): string
    {
        do {
            $id = bin2hex(random_bytes(8));
        } while ($id === self::ZERO_SPAN);

        return $id;
    }

    public function begin(?string $traceparent, ?string $tracestate, bool $trusted, float $sampleRatio): void
    {
        $parent = $trusted ? self::parse($traceparent) : null;
        $this->spanId = self::newSpanId();
        if ($parent !== null) {
            $this->traceId = $parent['trace_id'];
            $this->parentSpanId = $parent['span_id'];
            $this->sampled = $parent['sampled'];
            $this->tracestate = self::tracestate($tracestate);

            return;
        }
        $this->traceId = self::newTraceId();
        $this->parentSpanId = null;
        $this->tracestate = null;
        $this->sampled = self::decide($sampleRatio);
    }

    public function traceId(): string
    {
        return $this->traceId;
    }

    public function spanId(): string
    {
        return $this->spanId;
    }

    public function parentSpanId(): ?string
    {
        return $this->parentSpanId;
    }

    public function sampled(): bool
    {
        return $this->sampled;
    }

    public function state(): ?string
    {
        return $this->tracestate;
    }

    public function headerFor(string $spanId): string
    {
        return '00-'.$this->traceId.'-'.$spanId.'-'.($this->sampled ? '01' : '00');
    }

    /** @return array{trace_id: string, span_id: string} */
    public function logContext(): array
    {
        return ['trace_id' => $this->traceId, 'span_id' => $this->spanId];
    }

    private static function decide(float $ratio): bool
    {
        if (! is_finite($ratio) || $ratio <= 0.0) {
            return false;
        }
        if ($ratio >= 1.0) {
            return true;
        }

        return random_int(1, 1_000_000) <= (int) round($ratio * 1_000_000);
    }
}
