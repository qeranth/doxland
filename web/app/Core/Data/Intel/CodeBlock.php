<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;

final readonly class CodeBlock implements Block
{
    /**
     * @param  list<OutlineEntry>  $outline
     * @param  list<list<list<string>>>  $lines
     */
    public function __construct(
        private int $from,
        private int $to,
        public string $lang,
        public int $confidence,
        public string $source,
        public ?string $fence,
        public bool $highlighted,
        public array $outline,
        public array $lines,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, Scope $scope): self
    {
        Json::exact($data, ['type', 'from', 'to', 'lang', 'confidence', 'source', 'fence', 'highlighted', 'outline', 'lines'], 'code');
        [$from, $to] = $scope->range($data);
        $source = Json::enum($data, 'source', Vocabulary::SOURCES);
        if (($source === 'whole') !== ($scope->view === 'code')) {
            throw CoreUnavailable::malformed('source');
        }
        $fence = $data['fence'] === null ? null : Spans::text($data['fence'], false, Limits::FENCE_CHARS_MAX);
        if ($fence !== null && $source !== 'fence') {
            throw CoreUnavailable::malformed('fence');
        }
        $items = Json::list($data, 'outline');
        if (count($items) > Limits::OUTLINE_MAX) {
            throw CoreUnavailable::malformed('outline');
        }
        $outline = [];
        $previous = $from;
        foreach ($items as $item) {
            $entry = OutlineEntry::fromArray(Json::asObject($item, 'outline'), $previous, $to);
            $previous = $entry->line;
            $outline[] = $entry;
        }

        return new self(
            $from,
            $to,
            Json::enum($data, 'lang', Vocabulary::LANGUAGES),
            Json::int($data, 'confidence', 0, Limits::PERCENT_MAX),
            $source,
            $fence,
            Json::bool($data, 'highlighted'),
            $outline,
            Spans::lines($data, 'lines', Spans::CODE, false, $scope, $to - $from + 1),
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
