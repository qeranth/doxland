<?php

declare(strict_types=1);

namespace App\Core\Data;

use Carbon\CarbonImmutable;

final readonly class PowChallenge
{
    public const PATTERN = '/\Av1\.(paste|report|register)\.(1[6-9]|2[0-4])\.[1-9][0-9]{9}\.[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43}\z/';

    public function __construct(
        public string $challenge,
        public int $bits,
        public CarbonImmutable $expiresAt,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        return new self(
            challenge: Json::string($data, 'challenge', self::PATTERN, 200),
            bits: Json::int($data, 'bits', 16, 24),
            expiresAt: Json::time($data, 'expires_at'),
        );
    }
}
