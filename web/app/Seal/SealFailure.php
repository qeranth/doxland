<?php

declare(strict_types=1);

namespace App\Seal;

use RuntimeException;

final class SealFailure extends RuntimeException
{
    private function __construct(public readonly string $reason)
    {
        parent::__construct('A sealed value could not be '.($reason === 'refused' ? 'sealed' : 'opened').'.');
    }

    public static function invalid(): self
    {
        return new self('auth_failed');
    }

    public static function refused(): self
    {
        return new self('refused');
    }

    public static function missingKey(): self
    {
        return new self('missing_key');
    }
}
