<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\Data\Json;

final readonly class QuoteBlock implements Block
{
    /** @param list<list<list<string>>> $lines */
    public function __construct(
        private int $from,
        private int $to,
        public int $depth,
        public string $dir,
        public ?string $lang,
        public array $lines,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, Scope $scope): self
    {
        Json::exact($data, ['type', 'from', 'to', 'depth', 'dir', 'lang', 'lines'], 'quote');
        [$from, $to] = $scope->range($data);

        return new self(
            $from,
            $to,
            Json::int($data, 'depth', 1, Limits::QUOTE_DEPTH_MAX),
            Json::enum($data, 'dir', Vocabulary::DIRS),
            Json::nullableEnum($data, 'lang', Vocabulary::LANGS),
            Spans::lines($data, 'lines', Spans::PROSE, true, $scope, $to - $from + 1),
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
