<?php

declare(strict_types=1);

namespace App\Auth;

use Carbon\CarbonImmutable;
use UnexpectedValueException;

final readonly class RegisteredSession
{
    public function __construct(
        public string $id,
        public string $device,
        public CarbonImmutable $createdAt,
        public CarbonImmutable $lastSeenAt,
    ) {}

    public static function fromRow(object $row, string $device): self
    {
        $id = $row->id ?? null;
        $created = $row->created_at ?? null;
        $seen = $row->last_seen_at ?? null;
        if (! is_string($id) || ! is_string($created) || ! is_string($seen)) {
            throw new UnexpectedValueException('Malformed session row.');
        }

        return new self($id, $device, CarbonImmutable::parse($created)->utc(), CarbonImmutable::parse($seen)->utc());
    }
}
