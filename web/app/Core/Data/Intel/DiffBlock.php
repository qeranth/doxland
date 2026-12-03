<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;

final readonly class DiffBlock implements Block
{
    /**
     * @param  list<string>  $ops
     * @param  list<list<list<string>>>  $lines
     */
    public function __construct(
        private int $from,
        private int $to,
        public int $files,
        public int $hunks,
        public int $added,
        public int $removed,
        public bool $valid,
        public array $ops,
        public array $lines,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, Scope $scope): self
    {
        Json::exact($data, ['type', 'from', 'to', 'files', 'hunks', 'added', 'removed', 'valid', 'ops', 'lines'], 'diff');
        [$from, $to] = $scope->range($data);
        $count = $to - $from + 1;
        $ops = [];
        foreach (Json::list($data, 'ops') as $op) {
            if (! is_string($op) || ! in_array($op, Vocabulary::DIFF_OPS, true)) {
                throw CoreUnavailable::malformed('ops');
            }
            $ops[] = $op;
        }
        if (count($ops) !== $count) {
            throw CoreUnavailable::malformed('ops');
        }

        return new self(
            $from,
            $to,
            Json::int($data, 'files', 0, $count),
            Json::int($data, 'hunks', 0, $count),
            Json::int($data, 'added', 0, $count),
            Json::int($data, 'removed', 0, $count),
            Json::bool($data, 'valid'),
            $ops,
            Spans::lines($data, 'lines', Spans::DIFF, false, $scope, $count),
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
