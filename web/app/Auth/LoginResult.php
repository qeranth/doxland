<?php

declare(strict_types=1);

namespace App\Auth;

final readonly class LoginResult
{
    public function __construct(
        public LoginOutcome $outcome,
        public int $retryAfter = 0,
        public bool $pendingDiscarded = false,
        public ?string $userId = null,
    ) {}
}
