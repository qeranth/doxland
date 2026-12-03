<?php

declare(strict_types=1);

namespace App\Support\Internal;

use RuntimeException;

abstract class ServiceUnavailable extends RuntimeException
{
    public const DEFAULT_RETRY_AFTER = 30;

    public const DEADLINE_RETRY_AFTER = 5;

    final public function __construct(
        string $message,
        public readonly string $reason = 'unavailable',
        public readonly int $retryAfter = self::DEFAULT_RETRY_AFTER,
        public readonly ?string $field = null,
    ) {
        parent::__construct($message);
    }

    abstract public static function service(): string;

    abstract public function code(): string;

    public static function malformed(string $field): static
    {
        $field = preg_match('/\A[a-z_]{1,32}\z/', $field) === 1 ? $field : 'field';

        return new static(static::service().' returned a malformed response ('.$field.').', 'malformed', self::DEFAULT_RETRY_AFTER, $field);
    }

    public static function transport(): static
    {
        return new static(static::service().' is unreachable.', 'transport');
    }

    public static function status(int $status): static
    {
        return new static(static::service().' answered with status '.$status.'.', $status === 401 ? 'unauthorized' : 'status');
    }

    public static function oversized(): static
    {
        return new static(static::service().' response too large.', 'oversized');
    }

    public static function breakerOpen(int $retryAfter): static
    {
        return new static(static::service().' calls are suspended by the circuit breaker.', 'breaker_open', max(1, min(CircuitBreaker::MAX_OPEN_SECONDS, $retryAfter)));
    }

    public static function deadline(): static
    {
        return new static('The request deadline leaves no time for a '.static::service().' call.', 'deadline', self::DEADLINE_RETRY_AFTER);
    }

    public static function paused(int $retryAfter): static
    {
        return new static(static::service().' has paused this operation.', 'paused', max(1, min(3600, $retryAfter)));
    }
}
