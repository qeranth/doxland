<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

use App\Models\User;

final readonly class Assertion
{
    public function __construct(
        public User $user,
        public Passkey $passkey,
    ) {}
}
