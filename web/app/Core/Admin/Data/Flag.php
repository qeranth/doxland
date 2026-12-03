<?php

declare(strict_types=1);

namespace App\Core\Admin\Data;

use App\Core\CoreUnavailable;
use App\Core\Data\Json;
use App\Core\Data\PasteMeta;
use Carbon\CarbonImmutable;

final readonly class Flag
{
    public const TYPES = ['secret_leak', 'malicious_link', 'spam', 'personal_data', 'blocked_hash_match'];

    public const SEVERITIES = ['low', 'medium', 'high', 'critical'];

    public const STATUSES = ['open', 'confirmed', 'dismissed'];

    /**
     * @param  list<Evidence>  $evidence
     * @param  list<int>  $revisions
     */
    public function __construct(
        public string $id,
        public string $pasteId,
        public string $blobHash,
        public string $flagType,
        public string $severity,
        public string $detector,
        public string $summary,
        public array $evidence,
        public string $status,
        public CarbonImmutable $createdAt,
        public ?CarbonImmutable $resolvedAt,
        public ?string $resolvedBy,
        public ?string $resolutionNote,
        public array $revisions = [],
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $evidence = Json::list($data, 'evidence');
        if (count($evidence) > 20) {
            throw CoreUnavailable::malformed('evidence');
        }

        return new self(
            id: Json::string($data, 'id', Json::UUID),
            pasteId: Json::string($data, 'paste_id', Json::PASTE_ID),
            blobHash: Json::string($data, 'blob_hash', '/\A[0-9a-f]{64}\z/'),
            flagType: Json::enum($data, 'flag_type', self::TYPES),
            severity: Json::enum($data, 'severity', self::SEVERITIES),
            detector: Json::string($data, 'detector', '/\A[a-z0-9_]+(\.[a-z0-9_]+)*\z/', 64),
            summary: Json::string($data, 'summary', null, 200),
            evidence: array_map(static fn (mixed $item): Evidence => Evidence::fromArray(Json::asObject($item, 'evidence')), $evidence),
            status: Json::enum($data, 'status', self::STATUSES),
            createdAt: Json::time($data, 'created_at'),
            resolvedAt: Json::nullableTime($data, 'resolved_at'),
            resolvedBy: Json::nullableString($data, 'resolved_by', Json::UUID),
            resolutionNote: Json::nullableString($data, 'resolution_note', null, 500),
            revisions: array_key_exists('revisions', $data) ? self::revisions(Json::list($data, 'revisions')) : [],
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<int>
     */
    private static function revisions(array $items): array
    {
        if (count($items) > PasteMeta::MAX_REVISION) {
            throw CoreUnavailable::malformed('revisions');
        }
        $out = [];
        foreach ($items as $item) {
            if (! is_int($item) || $item < 1 || $item > PasteMeta::MAX_REVISION || ($out !== [] && $item <= $out[count($out) - 1])) {
                throw CoreUnavailable::malformed('revisions');
            }
            $out[] = $item;
        }

        return $out;
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'flag')), $items);
    }
}
