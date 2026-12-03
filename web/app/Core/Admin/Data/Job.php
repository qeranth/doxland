<?php

declare(strict_types=1);

namespace App\Core\Admin\Data;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;
use Carbon\CarbonImmutable;

final readonly class Job
{
    public const STATES = ['queued', 'running', 'done', 'dead'];

    public const MAX_ID = 999_999_999_999_999_999;

    public const ERRORS = [
        'valkey_unavailable', 'database_unavailable', 'retention_failed', 'blob_gc_failed',
        'unknown_kind', 'lease_expired', 'trending_failed', 'stats_failed', 'intel_failed', 'seal_migrate_failed',
    ];

    /** @param 'queued'|'running'|'done'|'dead' $state */
    public function __construct(
        public int $id,
        public string $kind,
        public string $state,
        public int $attempts,
        public int $maxAttempts,
        public CarbonImmutable $runAt,
        public ?string $lastError,
        public CarbonImmutable $createdAt,
        public ?CarbonImmutable $finishedAt,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $state = Json::enum($data, 'state', self::STATES);
        $finishedAt = Json::nullableTime($data, 'finished_at');
        if (($state === 'done' || $state === 'dead') !== ($finishedAt !== null)) {
            throw CoreUnavailable::malformed('finished_at');
        }
        $maxAttempts = Json::int($data, 'max_attempts', 1, 50);

        return new self(
            id: Json::int($data, 'id', 1, self::MAX_ID),
            kind: Json::string($data, 'kind', '/\A[a-z][a-z0-9_.]{1,47}\z/', 48),
            state: $state,
            attempts: Json::int($data, 'attempts', 0, 1_000_000),
            maxAttempts: $maxAttempts,
            runAt: Json::time($data, 'run_at'),
            lastError: Json::nullableString($data, 'last_error', '/\A[a-z][a-z0-9_]{0,63}\z/', 64),
            createdAt: Json::time($data, 'created_at'),
            finishedAt: $finishedAt,
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'job')), $items);
    }
}
