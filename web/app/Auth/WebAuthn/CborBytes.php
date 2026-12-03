<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

final readonly class CborBytes
{
    public function __construct(public string $bytes) {}
}
