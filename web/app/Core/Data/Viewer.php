<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;

final readonly class Viewer
{
    public const VAULT_ENTRY = '/\A[A-Za-z0-9_-]{842}\z/';

    public const CREW_ENTRY = '/\A[A-Za-z0-9_-]{782}\z/';

    public const MAX_VERSION = 2_147_483_647;

    public function __construct(
        public bool $isOwner,
        public bool $isStaff,
        public bool $canDelete,
        public bool $canComment,
        public bool $canReport,
        public bool $canEdit = false,
        public bool $canFork = false,
        public bool $canAppeal = false,
        public bool $canBookmark = false,
        public bool $bookmarked = false,
        public bool $canCollect = false,
        public bool $embeddable = false,
        public ?string $vaultEntry = null,
        public ?string $e2eRoot = null,
        public int $vaultVersion = 0,
        public ?string $crewEntry = null,
        public ?int $crewEpoch = null,
        public ?string $crewId = null,
        public ?string $crewTag = null,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $optional = static fn (string $key): bool => array_key_exists($key, $data) && Json::bool($data, $key);
        $isOwner = Json::bool($data, 'is_owner');
        $vaultEntry = array_key_exists('vault_entry', $data) ? Json::nullableString($data, 'vault_entry', self::VAULT_ENTRY) : null;
        $root = array_key_exists('e2e_root', $data) ? Json::nullableString($data, 'e2e_root', E2eRef::ENVELOPE_ID) : null;
        $version = array_key_exists('vault_version', $data) ? Json::int($data, 'vault_version', 0, self::MAX_VERSION) : ($vaultEntry === null ? 0 : 1);
        $crewEntry = array_key_exists('crew_entry', $data) ? Json::nullableString($data, 'crew_entry', self::CREW_ENTRY) : null;
        $crewEpoch = array_key_exists('crew_epoch', $data) && $data['crew_epoch'] !== null ? Json::int($data, 'crew_epoch', 1, self::MAX_VERSION) : null;
        $crewId = array_key_exists('crew_id', $data) ? Json::nullableString($data, 'crew_id', Json::UUID) : null;
        $crewTag = array_key_exists('crew_tag', $data) ? Json::nullableString($data, 'crew_tag', UserRef::CREW_TAG) : null;
        $crewParts = [$crewEntry, $crewEpoch, $crewId, $crewTag];
        $crewComplete = ! in_array(null, $crewParts, true);
        if (($vaultEntry !== null && (! $isOwner || $root === null)) || (($vaultEntry === null) !== ($version === 0))
            || (! $crewComplete && $crewParts !== [null, null, null, null]) || ($crewComplete && $root === null)) {
            throw CoreUnavailable::malformed('viewer');
        }

        return new self(
            isOwner: $isOwner,
            isStaff: Json::bool($data, 'is_staff'),
            canDelete: Json::bool($data, 'can_delete'),
            canComment: Json::bool($data, 'can_comment'),
            canReport: Json::bool($data, 'can_report'),
            canEdit: $optional('can_edit'),
            canFork: $optional('can_fork'),
            canAppeal: $optional('can_appeal'),
            canBookmark: $optional('can_bookmark'),
            bookmarked: $optional('bookmarked'),
            canCollect: $optional('can_collect'),
            embeddable: $optional('embeddable'),
            vaultEntry: $vaultEntry,
            e2eRoot: $root,
            vaultVersion: $version,
            crewEntry: $crewEntry,
            crewEpoch: $crewEpoch,
            crewId: $crewId,
            crewTag: $crewTag,
        );
    }

    /** @return array{root: string, entry: string|null, version: int, paste: string}|null */
    public function vault(PasteMeta $paste): ?array
    {
        if (! $this->isOwner || $this->e2eRoot === null || ! $paste->isProtected() || $paste->purpose !== null) {
            return null;
        }

        return ['root' => $this->e2eRoot, 'entry' => $this->vaultEntry, 'version' => $this->vaultVersion, 'paste' => $paste->id];
    }
}
