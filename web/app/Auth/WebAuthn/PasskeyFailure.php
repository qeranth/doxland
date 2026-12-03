<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

use RuntimeException;

final class PasskeyFailure extends RuntimeException
{
    public function __construct(public readonly string $reason)
    {
        parent::__construct('passkey verification failed');
    }

    public function suspended(): bool
    {
        return $this->reason === 'counter_regression' || $this->reason === 'suspended';
    }
}
