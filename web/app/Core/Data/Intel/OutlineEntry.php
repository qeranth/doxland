<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\Data\Json;

final readonly class OutlineEntry
{
    public function __construct(
        public string $kind,
        public string $name,
        public int $line,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, int $from, int $to): self
    {
        Json::exact($data, ['kind', 'name', 'line'], 'outline');

        return new self(
            Json::enum($data, 'kind', Vocabulary::OUTLINE_KINDS),
            Spans::text($data['name'], false, Limits::OUTLINE_NAME_CHARS_MAX),
            Json::int($data, 'line', $from, $to),
        );
    }
}
