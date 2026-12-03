<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class Group
{
    public const MAX_LOG_HEAD = 19_999;

    public function __construct(
        public GroupSummary $summary,
        public int $logHead,
        public int $nextSeq,
        public int $devicesVersion,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data, string $gid): self
    {
        Json::exact($data, [...GroupSummary::MEMBERS, 'log_head', 'next_seq', 'devices_version'], 'group');
        $summary = GroupSummary::fields($data);
        if (! hash_equals($gid, $summary->gid)) {
            throw CoreUnavailable::malformed('gid');
        }

        return new self(
            $summary,
            Json::int($data, 'log_head', 0, self::MAX_LOG_HEAD),
            Json::int($data, 'next_seq', 1),
            Json::int($data, 'devices_version', 0),
        );
    }

    /** @return array<string, mixed> */
    public function toArray(): array
    {
        return $this->summary->toArray() + ['log_head' => $this->logHead, 'next_seq' => $this->nextSeq, 'devices_version' => $this->devicesVersion];
    }
}
