<?php

declare(strict_types=1);

namespace App\Support;

final class RequestId
{
    private ?string $value = null;

    public static function isValid(string $value): bool
    {
        return preg_match('/\A[A-Za-z0-9-]{8,64}\z/', $value) === 1;
    }

    public static function generate(): string
    {
        return bin2hex(random_bytes(16));
    }

    public function set(string $value): void
    {
        $this->value = self::isValid($value) ? $value : self::generate();
    }

    public function value(): string
    {
        return $this->value ??= self::generate();
    }
}
