<?php

declare(strict_types=1);

namespace App\Core\Data;

use App\Core\CoreUnavailable;
use App\Core\Data\Intel\Kind;
use App\Core\Data\Intel\Vocabulary;
use Carbon\CarbonImmutable;

final readonly class PasteMeta
{
    public const VISIBILITIES = ['public', 'unlisted', 'private', 'crew'];

    public const CREW_MODES = ['public', 'members'];

    public const MAX_PHOTOS = 32;

    public const STATUSES = ['active', 'hidden', 'removed', 'deleted'];

    public const TOMBSTONE_REASONS = ['expired', 'burned', 'owner', 'token', 'purged', 'view_limit'];

    public const MAX_REVISION = 100;

    public const MAX_VIEWS = 1000;

    public const PURPOSES = ['bio', 'banner'];

    /**
     * @param  'public'|'unlisted'|'private'|'crew'  $visibility
     * @param  'active'|'hidden'|'removed'|'deleted'  $status
     * @param  'expired'|'burned'|'owner'|'token'|'purged'|'view_limit'|null  $tombstoneReason
     * @param  list<string>  $revisionChanges
     * @param  'auto'|'text'|'code'  $display
     * @param  'rich'|'elite'|null  $ownerRank
     * @param  'bio'|'banner'|null  $purpose
     * @param  array<string, int>  $reactions
     * @param  array{tag: string, mode: 'public'|'members'}|null  $crew
     */
    public function __construct(
        public string $id,
        public string $title,
        public ?string $ownerId,
        public ?string $ownerName,
        public string $syntax,
        public string $visibility,
        public string $status,
        public ?string $tombstoneReason,
        public bool $encrypted,
        public bool $burnAfterRead,
        public bool $hasPassword,
        public bool $commentsEnabled,
        public int $sizeBytes,
        public int $lineCount,
        public int $views,
        public int $commentCount,
        public bool $pinned,
        public CarbonImmutable $createdAt,
        public ?CarbonImmutable $expiresAt,
        public ?CarbonImmutable $statusChangedAt,
        public ?string $blobHash = null,
        public ?bool $hasCreatorIp = null,
        public int $revision = 1,
        public ?CarbonImmutable $updatedAt = null,
        public array $revisionChanges = ['created'],
        public string $revisionMessage = '',
        public bool $syntaxDetected = false,
        public ?ForkSource $forkedFrom = null,
        public ?int $maxViews = null,
        public ?int $viewsLeft = null,
        public bool $consumed = false,
        public ?E2eRef $e2e = null,
        public ?string $forkedFromId = null,
        public ?int $forkedFromRev = null,
        public string $display = 'auto',
        public ?Kind $kind = null,
        public ?string $lang = null,
        public ?string $dir = null,
        public ?string $ownerRank = null,
        public ?string $purpose = null,
        public ?ChannelState $channel = null,
        public bool $discoverable = false,
        public array $reactions = [],
        public ?CarbonImmutable $legacyUntil = null,
        public int $photoCount = 0,
        public ?UserRef $ownerRef = null,
        public ?array $crew = null,
        public ?string $vaultEntry = null,
        public ?string $e2eRoot = null,
        public int $vaultVersion = 0,
    ) {}

    /** @param array<array-key, mixed> $data */
    public static function fromArray(array $data): self
    {
        $blobHash = null;
        if (array_key_exists('blob_hash', $data)) {
            $blobHash = Json::nullableString($data, 'blob_hash', '/\A[0-9a-f]{64}\z/');
        }
        $hasCreatorIp = array_key_exists('has_creator_ip', $data) ? Json::bool($data, 'has_creator_ip') : null;
        $createdAt = Json::time($data, 'created_at');
        $revision = array_key_exists('revision', $data) ? Json::int($data, 'revision', 1, self::MAX_REVISION) : 1;
        $updatedAt = array_key_exists('updated_at', $data) ? Json::nullableTime($data, 'updated_at') : null;
        if (($revision === 1) !== ($updatedAt === null) || ($updatedAt !== null && $updatedAt->lessThan($createdAt))) {
            throw CoreUnavailable::malformed('updated_at');
        }
        $changes = array_key_exists('revision_changes', $data) ? Revision::changes($data, 'revision_changes') : ['created'];
        if (($revision === 1) !== ($changes === ['created'])) {
            throw CoreUnavailable::malformed('revision_changes');
        }
        $encrypted = Json::bool($data, 'encrypted');
        $burn = Json::bool($data, 'burn_after_read');
        $maxViews = array_key_exists('max_views', $data) && $data['max_views'] !== null ? Json::int($data, 'max_views', 1, self::MAX_VIEWS) : null;
        $viewsLeft = array_key_exists('views_left', $data) && $data['views_left'] !== null ? Json::int($data, 'views_left', 0, self::MAX_VIEWS) : null;
        if (($maxViews === null) !== ($viewsLeft === null) || ($maxViews !== null && ($burn || $viewsLeft > $maxViews))) {
            throw CoreUnavailable::malformed('max_views');
        }
        $forkedFromId = array_key_exists('forked_from_id', $data) ? Json::nullableString($data, 'forked_from_id', Json::PASTE_ID) : null;
        $forkedFromRev = array_key_exists('forked_from_rev', $data) && $data['forked_from_rev'] !== null
            ? Json::int($data, 'forked_from_rev', 1, self::MAX_REVISION)
            : null;
        if (($forkedFromId === null) !== ($forkedFromRev === null)) {
            throw CoreUnavailable::malformed('forked_from_rev');
        }
        $e2e = array_key_exists('e2e', $data) && $data['e2e'] !== null ? E2eRef::fromArray(Json::object($data, 'e2e')) : null;
        if ($e2e !== null && ! $encrypted) {
            throw CoreUnavailable::malformed('e2e');
        }
        $detected = array_key_exists('syntax_detected', $data) && Json::bool($data, 'syntax_detected');
        if ($detected && $encrypted) {
            throw CoreUnavailable::malformed('syntax_detected');
        }
        $syntax = Json::string($data, 'syntax', '/\A[a-z0-9]{1,16}\z/');
        $status = Json::enum($data, 'status', self::STATUSES);
        $display = self::display($data, $syntax, $detected, $encrypted);
        [$kind, $lang, $dir] = self::intel($data, $encrypted || $status === 'deleted');
        $ownerId = Json::nullableString($data, 'owner_id', Json::UUID);
        $visibility = Json::enum($data, 'visibility', self::VISIBILITIES);
        $ownerRank = Rank::optional($data, 'owner_rank');
        $purpose = array_key_exists('purpose', $data) ? Json::nullableEnum($data, 'purpose', self::PURPOSES) : null;
        if (($ownerId === null && $ownerRank !== null) || ($purpose !== null && ($ownerId === null || $visibility !== 'unlisted' || $encrypted))) {
            throw CoreUnavailable::malformed('owner_rank');
        }
        $channel = array_key_exists('channel', $data) ? ChannelState::fromArray(Json::object($data, 'channel')) : null;
        $discoverable = array_key_exists('discoverable', $data) && Json::bool($data, 'discoverable');
        $reactions = array_key_exists('reactions', $data) ? Reactions::counts($data['reactions'], 'reactions') : [];
        $protected = $visibility !== 'public' || $encrypted || $burn || $maxViews !== null || Json::bool($data, 'has_password');
        if (($discoverable && ($protected || $purpose !== null || $status !== 'active')) || ($reactions !== [] && ($protected || $purpose !== null))) {
            throw CoreUnavailable::malformed('discoverable');
        }
        $legacyUntil = array_key_exists('legacy_until', $data) ? Json::nullableTime($data, 'legacy_until') : null;
        $ownerName = Json::nullableString($data, 'owner_name', Json::USERNAME);
        $photoCount = array_key_exists('photo_count', $data) ? Json::int($data, 'photo_count', 0, self::MAX_PHOTOS) : 0;
        $crew = array_key_exists('crew', $data) && $data['crew'] !== null ? self::crew(Json::object($data, 'crew')) : null;
        $vaultEntry = array_key_exists('vault_entry', $data) ? Json::nullableString($data, 'vault_entry', Viewer::VAULT_ENTRY) : null;
        $e2eRoot = array_key_exists('e2e_root', $data) ? Json::nullableString($data, 'e2e_root', E2eRef::ENVELOPE_ID) : null;
        $vaultVersion = array_key_exists('vault_version', $data) ? Json::int($data, 'vault_version', 0, Viewer::MAX_VERSION) : ($vaultEntry === null ? 0 : 1);
        if (($vaultEntry !== null || $e2eRoot !== null) && (! $protected || $e2eRoot === null) || (($vaultEntry === null) !== ($vaultVersion === 0))) {
            throw CoreUnavailable::malformed('vault_entry');
        }
        if ($crew !== null && (($visibility === 'crew') !== ($crew['mode'] === 'members') || ($crew['mode'] === 'public' && $protected))) {
            throw CoreUnavailable::malformed('crew');
        }

        return new self(
            id: Json::string($data, 'id', Json::PASTE_ID),
            title: Json::string($data, 'title', null, 120),
            ownerId: $ownerId,
            ownerName: $ownerName,
            syntax: $syntax,
            visibility: $visibility,
            status: $status,
            tombstoneReason: Json::nullableEnum($data, 'tombstone_reason', self::TOMBSTONE_REASONS),
            encrypted: $encrypted,
            burnAfterRead: $burn,
            hasPassword: Json::bool($data, 'has_password'),
            commentsEnabled: Json::bool($data, 'comments_enabled'),
            sizeBytes: Json::int($data, 'size_bytes', 0, 2_097_152),
            lineCount: Json::int($data, 'line_count'),
            views: Json::int($data, 'views'),
            commentCount: Json::int($data, 'comment_count'),
            pinned: Json::bool($data, 'pinned'),
            createdAt: $createdAt,
            expiresAt: Json::nullableTime($data, 'expires_at'),
            statusChangedAt: Json::nullableTime($data, 'status_changed_at'),
            blobHash: $blobHash,
            hasCreatorIp: $hasCreatorIp,
            revision: $revision,
            updatedAt: $updatedAt,
            revisionChanges: $changes,
            revisionMessage: array_key_exists('revision_message', $data) ? Json::string($data, 'revision_message', null, 200) : '',
            syntaxDetected: $detected,
            forkedFrom: array_key_exists('forked_from', $data) && $data['forked_from'] !== null ? ForkSource::fromArray(Json::object($data, 'forked_from')) : null,
            maxViews: $maxViews,
            viewsLeft: $viewsLeft,
            consumed: array_key_exists('consumed', $data) && Json::bool($data, 'consumed'),
            e2e: $e2e,
            forkedFromId: $forkedFromId,
            forkedFromRev: $forkedFromRev,
            display: $display,
            kind: $kind,
            lang: $lang,
            dir: $dir,
            ownerRank: $ownerRank,
            purpose: $purpose,
            channel: $channel,
            discoverable: $discoverable,
            reactions: $reactions,
            legacyUntil: $legacyUntil,
            photoCount: $photoCount,
            ownerRef: UserRef::member($data, 'owner_ref', $ownerName, $ownerRank),
            crew: $crew,
            vaultEntry: $vaultEntry,
            e2eRoot: $e2eRoot,
            vaultVersion: $vaultVersion,
        );
    }

    /**
     * @param  array<array-key, mixed>  $data
     * @return array{tag: string, mode: 'public'|'members'}
     */
    private static function crew(array $data): array
    {
        Json::exact($data, ['tag', 'mode'], 'crew');

        return ['tag' => Json::string($data, 'tag', UserRef::CREW_TAG), 'mode' => Json::enum($data, 'mode', self::CREW_MODES)];
    }

    /**
     * @param  array<array-key, mixed>  $data
     * @return 'auto'|'text'|'code'
     */
    public static function display(array $data, string $syntax, bool $detected, bool $encrypted): string
    {
        if (! array_key_exists('display', $data)) {
            return ! $encrypted && $syntax !== 'text' && ! $detected ? 'code' : 'auto';
        }
        $display = Json::enum($data, 'display', Vocabulary::VIEWS);
        if (($encrypted && $display !== 'auto') || ($display === 'text' && $syntax !== 'text')) {
            throw CoreUnavailable::malformed('display');
        }

        return $display;
    }

    /**
     * @param  array<array-key, mixed>  $data
     * @return array{0: Kind|null, 1: string|null, 2: string|null}
     */
    private static function intel(array $data, bool $without): array
    {
        $kind = array_key_exists('kind', $data) && $data['kind'] !== null
            ? (Kind::parse($data['kind']) ?? throw CoreUnavailable::malformed('kind'))
            : null;
        $lang = array_key_exists('lang', $data) ? Json::nullableEnum($data, 'lang', Vocabulary::langsWithUndetermined()) : null;
        $dir = array_key_exists('dir', $data) ? Json::nullableEnum($data, 'dir', Vocabulary::DIRS) : null;
        if (($kind === null) !== ($lang === null) || ($kind === null) !== ($dir === null) || ($without && $kind !== null)) {
            throw CoreUnavailable::malformed('kind');
        }

        return [$kind, $lang, $dir];
    }

    /**
     * @param  list<mixed>  $items
     * @return list<self>
     */
    public static function listFrom(array $items): array
    {
        return array_map(static fn (mixed $item): self => self::fromArray(Json::asObject($item, 'paste')), $items);
    }

    public function isAnonymous(): bool
    {
        return $this->ownerName === null;
    }

    public function isEphemeral(): bool
    {
        return $this->burnAfterRead || $this->maxViews !== null;
    }

    public function lastModified(): CarbonImmutable
    {
        return $this->updatedAt ?? $this->createdAt;
    }

    public function visibilityRank(): int
    {
        return self::rank($this->visibility, $this->hasPassword);
    }

    public static function rank(string $visibility, bool $hasPassword): int
    {
        return match (true) {
            $visibility === 'private', $visibility === 'crew' => 0,
            $visibility === 'unlisted', $hasPassword => 1,
            default => 2,
        };
    }

    public function isListable(): bool
    {
        return $this->status === 'active'
            && $this->visibility === 'public'
            && ! $this->consumed
            && ($this->expiresAt === null || $this->expiresAt->isFuture());
    }

    public function isEmbeddable(): bool
    {
        return $this->status === 'active'
            && ($this->visibility === 'public' || $this->visibility === 'unlisted')
            && ! $this->hasPassword
            && ! $this->isEphemeral()
            && ! $this->encrypted
            && ($this->expiresAt === null || $this->expiresAt->isFuture());
    }

    public function isV2(): bool
    {
        return $this->encrypted && $this->e2e !== null;
    }

    public function isProtected(): bool
    {
        return $this->purpose === null
            && ($this->visibility !== 'public' || $this->encrypted || $this->hasPassword || $this->isEphemeral());
    }

    public function isLegacy(): bool
    {
        return $this->legacyUntil !== null;
    }

    public function isListablePublic(): bool
    {
        return $this->purpose === null && $this->status === 'active' && ! $this->isProtected();
    }
}
