<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;

final readonly class ParagraphBlock implements Block
{
    /**
     * @param  list<string>  $joins
     * @param  list<list<list<string>>>  $lines
     */
    public function __construct(
        private int $from,
        private int $to,
        public string $dir,
        public ?string $lang,
        public bool $reflow,
        public array $joins,
        public array $lines,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, Scope $scope): self
    {
        Json::exact($data, ['type', 'from', 'to', 'dir', 'lang', 'reflow', 'joins', 'lines'], 'paragraph');
        [$from, $to] = $scope->range($data);
        $count = $to - $from + 1;
        $reflow = Json::bool($data, 'reflow');
        $joins = [];
        foreach (Json::list($data, 'joins') as $join) {
            if ($join !== ' ' && $join !== '') {
                throw CoreUnavailable::malformed('joins');
            }
            $joins[] = $join;
        }
        if (count($joins) !== ($reflow ? $count - 1 : 0)) {
            throw CoreUnavailable::malformed('joins');
        }

        return new self(
            $from,
            $to,
            Json::enum($data, 'dir', Vocabulary::DIRS),
            Json::nullableEnum($data, 'lang', Vocabulary::LANGS),
            $reflow,
            $joins,
            Spans::lines($data, 'lines', Spans::PROSE, true, $scope, $count),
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
