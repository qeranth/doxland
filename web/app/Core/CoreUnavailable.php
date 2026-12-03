<?php

declare(strict_types=1);

namespace App\Core;

use App\Support\Internal\CircuitBreaker;
use RuntimeException;

final class CoreUnavailable extends RuntimeException
{
    public const DEFAULT_RETRY_AFTER = 30;

    public const DEADLINE_RETRY_AFTER = 5;

    public function __construct(
        string $message,
        public readonly string $reason = 'unavailable',
        public readonly int $retryAfter = self::DEFAULT_RETRY_AFTER,
        public readonly ?string $field = null,
    ) {
        parent::__construct($message);
    }

    public static function malformed(string $field): self
    {
        $field = preg_match('/\A[a-z_]{1,32}\z/', $field) === 1 ? $field : 'field';

        return new self('Core returned a malformed response ('.$field.').', 'malformed', self::DEFAULT_RETRY_AFTER, $field);
    }

    public static function transport(): self
    {
        return new self('Core is unreachable.', 'transport');
    }

    public static function status(int $status): self
    {
        return new self('Core answered with status '.$status.'.', $status === 401 ? 'unauthorized' : 'status');
    }

    public static function oversized(): self
    {
        return new self('Core response too large.', 'oversized');
    }

    public static function breakerOpen(int $retryAfter): self
    {
        return new self('Core calls are suspended by the circuit breaker.', 'breaker_open', max(1, min(CircuitBreaker::MAX_OPEN_SECONDS, $retryAfter)));
    }

    public static function deadline(): self
    {
        return new self('The request deadline leaves no time for a core call.', 'deadline', self::DEADLINE_RETRY_AFTER);
    }
}
