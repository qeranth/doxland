<?php

declare(strict_types=1);

namespace App\Core\Data;

final readonly class ChannelState
{
    public const VERDICTS = ['clean', 'flagged', 'incomplete', 'pending'];

    /** @param 'clean'|'flagged'|'incomplete'|'pending'|null $verdict */
    public function __construct(
        public bool $suppressed,
        public ?string $verdict,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        Json::exact($data, ['suppressed', 'verdict'], 'channel');

        return new self(Json::bool($data, 'suppressed'), Json::nullableEnum($data, 'verdict', self::VERDICTS));
    }
}
