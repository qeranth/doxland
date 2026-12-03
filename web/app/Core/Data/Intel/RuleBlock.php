<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;

final readonly class RuleBlock implements Block
{
    public function __construct(
        private int $from,
        private int $to,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, Scope $scope): self
    {
        Json::exact($data, ['type', 'from', 'to'], 'rule');
        [$from, $to] = $scope->range($data);
        if ($from !== $to) {
            throw CoreUnavailable::malformed('to');
        }

        return new self($from, $to);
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
