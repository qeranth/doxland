<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;

final readonly class HeadingBlock implements Block
{
    /** @param list<list<string>> $spans */
    public function __construct(
        private int $from,
        private int $to,
        public int $level,
        public string $dir,
        public ?string $lang,
        public array $spans,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, Scope $scope): self
    {
        Json::exact($data, ['type', 'from', 'to', 'level', 'dir', 'lang', 'spans'], 'heading');
        [$from, $to] = $scope->range($data);
        if ($to - $from > 1) {
            throw CoreUnavailable::malformed('to');
        }

        return new self(
            $from,
            $to,
            Json::int($data, 'level', 1, Limits::HEADING_LEVEL_MAX),
            Json::enum($data, 'dir', Vocabulary::DIRS),
            Json::nullableEnum($data, 'lang', Vocabulary::LANGS),
            Spans::line($data['spans'], Spans::PROSE, true, $scope),
        );
    }

    public function from(): int
    {
        return $this->from;
    }

    public function to(): int
    {
        return $this->to;
    }
}
