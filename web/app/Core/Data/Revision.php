<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use Carbon\CarbonImmutable;

final readonly class Revision
{
    public const CHANGES = ['created', 'title', 'content', 'syntax', 'display', 'visibility', 'expiry'];

    public const MAX_CHANGES = 6;

    public const REMOVERS = ['owner', 'staff'];

    public const MAX_ITEMS = 100;

    /**
     * @param  'public'|'unlisted'|'private'|'crew'  $visibility
     * @param  list<string>  $changes
     * @param  'auto'|'text'|'code'  $display
     */
    public function __construct(
        public string $pasteId,
        public int $revision,
        public bool $current,
        public string $title,
        public string $syntax,
        public bool $syntaxDetected,
        public string $visibility,
        public ?CarbonImmutable $expiresAt,
        public int $sizeBytes,
        public int $lineCount,
        public array $changes,
        public string $message,
        public CarbonImmutable $createdAt,
        public ?CarbonImmutable $supersededAt,
        public ?RevisionRemoval $removed,
        public ?E2eRef $e2e,
        public ?string $blobHash = null,
        public string $display = 'auto',
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $revision = Json::int($data, 'revision', 1, PasteMeta::MAX_REVISION);
        $current = Json::bool($data, 'current');
        $supersededAt = Json::nullableTime($data, 'superseded_at');
        $createdAt = Json::time($data, 'created_at');
        if ($current !== ($supersededAt === null) || ($supersededAt !== null && $supersededAt->lessThan($createdAt))) {
            throw CoreUnavailable::malformed('superseded_at');
        }
        $changes = self::changes($data, 'changes');
        if (($revision === 1) !== ($changes === ['created'])) {
            throw CoreUnavailable::malformed('changes');
        }
        if (! array_key_exists('removed', $data)) {
            throw CoreUnavailable::malformed('removed');
        }
        $removed = $data['removed'] === null ? null : RevisionRemoval::fromArray(Json::object($data, 'removed'));
        if ($removed !== null && $current) {
            throw CoreUnavailable::malformed('removed');
        }
        $e2e = $data['e2e'] ?? null;
        if (! array_key_exists('e2e', $data)) {
            throw CoreUnavailable::malformed('e2e');
        }
        $blobHash = array_key_exists('blob_hash', $data) ? Json::nullableString($data, 'blob_hash', '/\A[0-9a-f]{64}\z/') : null;
        $title = Json::string($data, 'title', null, 120);
        $message = Json::string($data, 'message', null, 200);
        $syntax = Json::string($data, 'syntax', '/\A[a-z0-9]{1,16}\z/');
        $detected = Json::bool($data, 'syntax_detected');
        $size = Json::int($data, 'size_bytes', 0, 2_097_152);
        $lines = Json::int($data, 'line_count', 0, 2_097_152);
        if ($removed !== null && ($title !== '' || $message !== '' || $size !== 0 || $lines !== 0 || $e2e !== null)) {
            throw CoreUnavailable::malformed('removed');
        }

        return new self(
            pasteId: Json::string($data, 'paste_id', Json::PASTE_ID),
            revision: $revision,
            current: $current,
            title: $title,
            syntax: $syntax,
            syntaxDetected: $detected,
            visibility: Json::enum($data, 'visibility', PasteMeta::VISIBILITIES),
            expiresAt: Json::nullableTime($data, 'expires_at'),
            sizeBytes: $size,
            lineCount: $lines,
            changes: $changes,
            message: $message,
            createdAt: $createdAt,
            supersededAt: $supersededAt,
            removed: $removed,
            e2e: $e2e === null ? null : E2eRef::fromArray(Json::asObject($e2e, 'e2e')),
            blobHash: $blobHash,
            display: PasteMeta::display($data, $syntax, $detected, $e2e !== null),
        );
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items, ?string $pasteId = null): array
    {
        if (count($items) > self::MAX_ITEMS) {
            throw CoreUnavailable::malformed('items');
        }
        $revisions = [];
        $previous = null;
        foreach ($items as $item) {
            $revision = self::fromArray(Json::asObject($item, 'revision'));
            if (($pasteId !== null && $revision->pasteId !== $pasteId) || ($previous !== null && $revision->revision >= $previous)) {
                throw CoreUnavailable::malformed('revision');
            }
            $previous = $revision->revision;
            $revisions[] = $revision;
        }

        return $revisions;
    }

    /**
     * @param  array<array-key, mixed>  $data
     * @return list<string>
     */
    public static function changes(array $data, string $key): array
    {
        $items = Json::list($data, $key);
        if ($items === [] || count($items) > self::MAX_CHANGES) {
            throw CoreUnavailable::malformed($key);
        }
        $seen = [];
        foreach ($items as $item) {
            if (! is_string($item) || ! in_array($item, self::CHANGES, true) || isset($seen[$item])) {
                throw CoreUnavailable::malformed($key);
            }
            $seen[$item] = true;
        }

        return array_values(array_filter(self::CHANGES, static fn (string $change): bool => isset($seen[$change])));
    }

    public function isRemoved(): bool
    {
        return $this->removed !== null;
    }
}
