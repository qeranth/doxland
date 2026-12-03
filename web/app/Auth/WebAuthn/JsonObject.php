<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

final readonly class JsonObject
{
    /** @param array<string, mixed> $members */
    public function __construct(public array $members) {}

    /** @return array<string, mixed> */
    public static function members(mixed $value): array
    {
        if (! $value instanceof self) {
            throw new PasskeyFailure('json_shape');
        }

        return $value->members;
    }
}
