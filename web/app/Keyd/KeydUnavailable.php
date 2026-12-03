<?php

declare(strict_types=1);

namespace App\Keyd;

use RuntimeException;

final class KeydUnavailable extends RuntimeException
{
    public const RETRY_AFTER = 30;

    public const REASONS = ['sealed', 'unreachable', 'denied', 'malformed', 'limit', 'busy', 'failed'];

    private function __construct(public readonly string $reason)
    {
        parent::__construct('The key service is not available ('.$reason.').');
    }

    public static function of(string $reason): self
    {
        return new self(in_array($reason, self::REASONS, true) ? $reason : 'failed');
    }

    public static function sealed(): self
    {
        return new self('sealed');
    }

    public static function unreachable(): self
    {
        return new self('unreachable');
    }

    public static function malformed(): self
    {
        return new self('malformed');
    }

    public function isSealed(): bool
    {
        return $this->reason === 'sealed';
    }
}
